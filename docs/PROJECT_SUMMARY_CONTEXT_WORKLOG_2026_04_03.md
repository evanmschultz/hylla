# Project Summary Context Worklog

Date: 2026-04-03

Scope:

- repair package and project summary inputs so they reflect the actual product/module meaning
- keep the existing bottom-up child-summary build, but add the missing context layers we agreed on
- feed repo-level docs and repo metadata into project summaries
- decide and implement when package dependency summaries should be included
- keep repo metadata and project snapshot lineage compatible with the new summary model
- add package-scoped verification that proves the new summary model is real, not test-shaped fiction

## Confirmed Current Behavior

- block summaries use direct in-repo dependency summaries plus direct child summaries
- block prompts also include stdlib and third-party dependency docstrings as supporting prompt context
- package summaries use only:
  - package docstring
  - direct child block summaries
- project summaries use only:
  - project docstring
  - direct child package summaries
- package dependency summaries are not included
- project dependency summaries are not included
- repo README/top-level docs are not included
- repo metadata is not included in project summary prompts

## Why Tillsyn Is Wrong

- structural ingest seeds the project docstring from a root package doc comment
- for `tillsyn`, that root package doc comment comes from `embedded_markdown_docs.go`
- that comment describes `tillsyndocs`, not the `tillsyn` product
- project enrichment then builds the project prompt from:
  - project id
  - that docstring
  - direct child package summaries
- the GitHub README is never part of the project-summary prompt path

## Concrete Change Map

### 1. Shared Enrichment Input Shape

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/core/enrichment.go`

Changes needed:

- extend `core.EnrichmentInput` for container summaries with explicit richer context instead of overloading `ChildIDs`
- add fields for package dependency ids / summaries where appropriate
- add fields for repo-level summary context on project inputs:
  - artifact metadata snapshot
  - top-level docs / README-derived text
  - project snapshot lineage metadata that should be visible to the prompt
- keep `SummaryContextIDs` truthful so we can audit what context actually fed each summary

### 2. Storage Interface And Input Loading

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ports/storage.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/adapters/storage/dgraph/enrichment.go`

Changes needed:

- package enrichment inputs must load package dependency ids, not only child ids
- project enrichment inputs must load repo metadata context and not only child ids/docstring
- likely add one dedicated repo-context loader or extend project-input loading carefully enough that tests and callers stay clear
- keep block input loading as-is except where context-id accounting needs to distinguish child vs dependency provenance

### 3. Repo Metadata Must Persist Project Summary Context

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/core/metadata.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/ingest_metadata.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/adapters/storage/dgraph/activation.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/resources/schema/dgraph_v25.dql`

Changes needed:

- add explicit artifact-metadata fields for repo-level summary context, at minimum:
  - README markdown or normalized README text
  - optional top-level markdown docs collection or trimmed summary-oriented version of them
- keep existing lineage metadata:
  - snapshot descriptors
  - repo_project_snapshots
  - latest tag / release / module version / git describe
  - llm cost summary
- ensure metadata load/upsert/query paths round-trip the new repo-doc fields

### 4. Ingest Must Collect Repo-Level Docs

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/mcp_ingest.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/inspect.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/ingest_plan.go`
- any shared helper package extracted for repo-doc collection

Changes needed:

- collect README and agreed top-level markdown docs during ingest/update
- normalize them into stored artifact metadata
- update them on new ingests and updates just like other metadata
- define exactly which files count as project-summary context:
  - README first
  - selected top-level docs second
  - avoid flooding the prompt with every markdown file blindly

### 5. Project Docstring Seeding Needs To Be Demoted

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ingest/structural/service.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ingest/structural/service_test.go`

Changes needed:

- stop treating a root package doc comment as the project identity
- either:
  - leave project docstring empty when no real project-level docstring exists, or
  - keep root package docstring as weak supporting context only
- rewrite the current fallback test to reflect the intended product-level behavior instead of the old package-centric behavior

### 6. Summary Scheduling And Context Assembly

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ingest/enrichment/service.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ingest/enrichment/block_groups.go`

Changes needed:

- keep block scheduling dependency-aware as it is now
- make package work items optionally dependency-aware using direct package deps where we decide they matter
- make project work items include:
  - direct child package summaries
  - repo metadata context
  - repo-doc context
- distinguish context provenance in code and in persisted `SummaryContextIDs`
- avoid pretending repo metadata/docs are ordinary child ids

### 7. Prompt Construction Must Split By Node Type

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ingest/enrichment/service.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/ingest/enrichment/prompt_test.go`

Changes needed:

- the current generic container prompt is too weak and too uniform
- split prompt builders into at least:
  - block
  - package
  - project
- package prompt should explicitly separate:
  - package docstring
  - child summaries
  - dependency summaries when included
- project prompt should explicitly separate:
  - project docstring if present
  - repo/product description from README/top-level docs
  - lineage metadata highlights
  - child package summaries

### 8. Explorer / MCP Follow-Through

Files:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/mcp_queries.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/mcp_tools.go`
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/tui/graph_explorer.go`

Changes needed:

- artifact overview should surface the repo-doc fields once stored
- node detail / metadata detail should expose the new project-summary context fields so dogfooding can inspect them directly
- TUI markdown detail should show enough raw/source context to verify the new summary path

## Open Design Decisions To Keep Honest

- package dependency summaries:
  - likely use direct `DepsPackage` summaries only
  - do not recursively flood package prompts with transitive dependency trees
- project summaries:
  - should use direct child package summaries
  - should use repo README / selected top-level docs
  - should use repo metadata highlights
  - should not use every descendant node directly if the package summaries already roll those up
- repo metadata node:
  - remains lineage metadata, not a code node
  - but must carry the stored repo-doc context used for project summaries

## Verification Plan For This Slice

- package-scoped verification only before manual reingest:
  - `mage checkPkg ./internal/ingest/enrichment`
  - `mage checkPkg ./internal/ingest/structural`
  - `mage checkPkg ./internal/adapters/storage/dgraph`
  - `mage checkPkg ./internal/cli`
  - `mage checkPkg ./internal/cli/tui` if explorer metadata rendering changes
- then manual DB reset + reingest dogfood
- after implementation, create a separate explicit validation checklist doc for:
  - DB node shape
  - repo metadata shape
  - project/package/block summaries
  - summary context ids
  - MCP overview
  - TUI detail rendering

## Progress Notes

- 2026-04-03: confirmed the current bottom-up summary build is real but incomplete:
  - blocks use child summaries + in-repo dependency summaries
  - packages use child summaries only
  - projects use child summaries only
- 2026-04-03: confirmed `tillsyn` project summary is wrong because project docstring seeding is package-centric and README/repo-doc context is absent
- 2026-04-03: confirmed artifact metadata already stores lineage fields we can feed into project prompts, but does not yet persist README/top-level markdown context
