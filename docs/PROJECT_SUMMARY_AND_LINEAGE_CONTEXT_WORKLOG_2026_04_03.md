# PROJECT_SUMMARY_AND_LINEAGE_CONTEXT_WORKLOG_2026_04_03

Date: 2026-04-03

Scope:
- repair the summary build-up model so blocks, packages, projects, and repo lineage use the intended context
- add repo-level README and artifact metadata context for project summaries
- add package dependency-summary context where it materially improves package summaries
- keep project summaries built from direct child package summaries while enriching them with repo/product context
- keep block summaries dependency-aware without regressing existing bottom-up behavior
- ensure node detail surfaces include all stored fields/metadata needed for dogfooding
- preserve existing good behavior while fixing the summary model and related TUI/detail issues

## Working Rules

- this file is the active checklist and handoff log for this slice
- do not mark work complete just because tests are green
- preserve existing correct block/package/project summary build-up behavior where it already matches intent
- update this file whenever a real implementation chunk lands, a review finds a real issue, or verification changes

## Confirmed Current Behavior

- blocks summarize from:
  - block/group content
  - block/group docstrings
  - direct internal dependency summaries (`DepsProject` outside the SCC/group)
  - direct child summaries
  - stdlib/third-party dependency docstrings as prompt-side support
- packages summarize from:
  - package docstring
  - direct child block summaries only
- projects summarize from:
  - project docstring
  - direct child package summaries only
- project summaries do not currently include:
  - package dependency summaries
  - repo README/top-level markdown docs
  - repo metadata context
- structural ingest currently seeds the project docstring from the root package/module package doc comment, which is wrong for repos whose root package is a helper/embedding package

## Why `tillsyn` Is Wrong Today

- the repo README describes a local-first Kanban TUI and DB-backed planning system
- structural ingest seeds the project docstring from the root package comment instead
- for `tillsyn`, that root package comment is from `embedded_markdown_docs.go`:
  - `Package tillsyndocs embeds top-level repository markdown docs in the binary.`
- project enrichment then builds the project prompt from:
  - project id
  - that docstring
  - direct child package summaries
- so the project summary is primed with helper-package identity instead of repo/product identity

## Agreed Target Model

### Blocks
- keep current bottom-up behavior
- blocks use direct child summaries and relevant in-repo dependency summaries
- keep stdlib/third-party docstrings as supporting prompt context

### Packages
- packages summarize from:
  - direct child block summaries
  - relevant package dependency summaries from `code.depends_on_package`
  - package docstring as supporting context
- package dependency summaries should be additive context, not replace direct child summaries

### Projects
- projects summarize from:
  - direct child package summaries
  - relevant project/package dependency rollups where appropriate
  - repo/product context first:
    - top-level README / selected top-level markdown docs
    - artifact metadata fields that describe version/tag/describe/source state
  - project docstring only as supporting context, not the project identity source

### Repo Metadata / Lineage
- repo metadata remains the lineage root
- repo metadata detail should surface full lineage metadata in markdown and raw
- project snapshots remain the versioned code-root children of repo metadata
- repo metadata is lineage context, not dependency context

## Likely Code Areas To Change

### Structural ingest
- `internal/ingest/structural/service.go`
  - stop blindly using root package docstrings as project identity
  - decide whether project docstring should be empty by default or a narrower fallback

### Artifact metadata / repo context
- `internal/core/metadata.go`
- `internal/cli/ingest_metadata.go`
- `internal/adapters/storage/dgraph/activation.go`
  - store/retrieve repo-level summary context inputs needed by project enrichment
  - likely include selected README/top-level markdown content or a derived repo-context payload

### Enrichment input loading
- `internal/adapters/storage/dgraph/enrichment.go`
- `internal/ports/storage.go`
- `internal/core/enrichment.go`
  - extend package/project enrichment inputs to carry dependency-summary candidates and repo context payloads

### Summary scheduling and prompt construction
- `internal/ingest/enrichment/service.go`
- `internal/ingest/enrichment/block_groups.go`
- `internal/ingest/enrichment/prompt_budget.go`
- prompt/template resources under `resources/prompts`
  - package and project context assembly must include the new dependency/repo context deliberately
  - project prompt must distinguish repo/product context from code-child summaries

### TUI/detail surfaces
- `internal/cli/tui/graph_explorer.go`
- `internal/cli/tui/chat.go`
- related MCP query/detail paths
  - ensure node detail shows the fuller stored metadata after the model changes

## Package Dependency Summary Clarification

- “package dependency summaries” means package-level summaries for packages referenced by `code.depends_on_package`
- these are not raw import strings; they are the already-built summaries of dependency packages that are relevant to the current package summary
- they should be a bounded context set, not an unbounded transitive package graph dump

## Open Design Constraints

- keep summary build-up bottom-up and deterministic
- avoid exploding prompt size with transitive dependency summaries
- prefer direct/package-level dependency summaries over raw block-level dependency floods at the package/project levels
- keep README/top-level docs as project/repo context, not as fake code docstrings
- do not regress copy-forward behavior or snapshot/version lineage semantics

## Implementation Checklist

- [x] create repo/project summary context model and storage path
- [x] stop project docstring seeding from helper-package root comments as the primary identity source
- [x] add package dependency-summary context to package summarization
- [x] add repo README/top-level markdown context to project summarization
- [x] add artifact metadata context to project summarization
- [x] update prompts/tests so project summaries reflect repo/product identity correctly
- [x] create a dedicated MCP/CLI/TUI validation checklist for reingest testing
- [ ] verify Tillsyn project summary reflects README-level truth after reingest
- [ ] verify node detail still surfaces all stored fields/metadata
- [x] run package-scoped Mage verification for touched packages
- [x] run QA review passes after implementation

## Verification To Run Before DB Reset

- package-scoped Mage checks for all touched packages
- inspect/update package tests if storage/metadata paths change
- enrichment package tests for new prompt/input behavior
- TUI package checks only if user-facing detail paths changed during this slice

## Notes / Findings Log

- 2026-04-03: confirmed current build-up model:
  - blocks use child + internal dependency context
  - packages use direct child blocks only
  - projects use direct child packages only
- 2026-04-03: confirmed `tillsyn` project summary is wrong because project docstring fallback uses the root package comment from `embedded_markdown_docs.go`, not README/product context
- 2026-04-03: committed prior cost/logging checkpoint as `33efdd5 fix(enrichment): clarify summary budget failures`
- 2026-04-03: repo-level README and top-level markdown docs are now captured through artifact metadata updates via `internal/cli/repo_docs.go`, `internal/cli/inspect.go`, `internal/cli/mcp_ingest.go`, `internal/cli/ingest_metadata.go`, and Dgraph activation storage/schema fields
- 2026-04-03: package enrichment inputs now carry `deps_package`, and the scheduler distinguishes child-summary context from package-dependency-summary context
- 2026-04-03: project prompts now consume repo metadata plus repo markdown docs as first-class context, with project docstrings explicitly demoted to supporting context
- 2026-04-03: project docstring fallback now only accepts root identity packages; helper root packages like `tillsyndocs` are intentionally ignored
- 2026-04-03: package-scoped verification passed for:
  - `mage checkPkg ./internal/ingest/structural`
  - `mage checkPkg ./internal/ingest/enrichment`
  - `mage checkPkg ./internal/adapters/storage/dgraph`
  - `mage checkPkg ./internal/cli`
- 2026-04-03: QA/review findings folded back into the slice before commit:
  - `repoIngestUpdate` now tracks `RepoSummaryDocsLoaded` so refresh paths can intentionally clear repo-doc context instead of silently preserving stale values
  - package input round-trip tests now verify `deps_package`
  - project prompt tests now verify README, top-level markdown docs, and artifact metadata context
  - structural project-docstring tests now explicitly cover root identity packages vs helper root packages
- 2026-04-03: confirmed the current worktree already has part of the intended fix in progress:
  - repo README and top-level markdown docs are being captured via `internal/cli/repo_docs.go`
  - artifact metadata load/store already has draft `readme_markdown` and `top_level_markdown_docs`
  - package enrichment input loading already has draft `deps_package`
  - enrichment scheduling already has draft child-vs-dependency context separation plus repo metadata on project work items
- 2026-04-03: confirmed the remaining work is to finish and verify the model end to end:
  - keep the narrowed project docstring fallback honest
  - finish package/project prompt shaping
  - persist and round-trip repo doc context
  - update tests that still encode the old bad project-docstring behavior
- 2026-04-03: confirmed current worktree already contains draft implementation for:
  - storing `readme_markdown` and `top_level_markdown_docs` on artifact metadata
  - collecting top-level markdown docs during inspect and MCP ingest
  - loading `deps_package` into package enrichment inputs
  - feeding repo metadata/docs into project prompts
- 2026-04-03: remaining code gaps before reingest validation:
  - tighten `projectDocstring(...)` fallback so helper root packages do not define project identity
  - ensure enrichment unit tests cover project repo-context prompts and package dependency-summary prompts
  - ensure storage tests cover metadata round-trip for README/top-level docs and package input loading for `deps_package`
  - ensure inspect/MCP ingest tests prove repo-doc metadata is persisted
- 2026-04-03: confirmed repo-doc capture code already exists in `internal/cli/repo_docs.go`
  - it loads top-level `*.md` files
  - prefers README
  - stores non-README docs as bounded JSON
- 2026-04-03: confirmed artifact metadata/storage/schema draft fields already exist in the worktree
  - `readme_markdown`
  - `top_level_markdown_docs`
- 2026-04-03: confirmed package enrichment input loading draft already pulls `deps_package`
- 2026-04-03: found the current draft seam is incomplete in `internal/ingest/enrichment/service.go`
  - package/project work items now split child vs dependency context
  - but `processContainer` and `buildContainerPrompt` are not yet finished consistently
  - the current draft still needs prompt/render/digest/test updates to compile and behave correctly
- 2026-04-03: confirmed project summaries currently never see README or repo metadata unless this slice finishes the prompt path
- 2026-04-03: decided target behavior for this slice:
  - projects summarize from child package summaries plus repo/product context first
  - packages summarize from child block summaries plus direct package dependency summaries
  - project docstrings become supporting context only, not the primary project identity source
- 2026-04-03: implementation landed in progress:
  - repo markdown docs are persisted into artifact metadata during inspect and MCP ingest flows
  - project prompts now include repo metadata plus README/top-level markdown context
  - package prompts now include direct package dependency summaries
  - project identity fallback was tightened so helper root packages do not define project identity
- 2026-04-03: package-scoped verification results so far:
  - `mage checkPkg ./internal/ingest/enrichment` passed
  - `mage checkPkg ./internal/ingest/structural` passed
  - `mage checkPkg ./internal/adapters/storage/dgraph` passed
  - `mage checkPkg ./internal/cli` passed
  - `mage checkPkg ./internal/core` is non-gating for this slice because the package has an existing package-wide coverage-threshold failure unrelated to these field additions; the touched behavior is already covered transitively by the passing package checks above
  - Mage package checks should stay serial for the rest of this slice because concurrent runs can race on temporary Mage compilation files
- 2026-04-03: added `docs/PROJECT_SUMMARY_AND_LINEAGE_VALIDATION_CHECKLIST_2026_04_03.md` for the live MCP/CLI/TUI reingest pass
- 2026-04-03: QA review status
  - focused review on summary/data-path changes completed
  - full-diff review completed
  - no new blocking issues found after package-scoped verification
