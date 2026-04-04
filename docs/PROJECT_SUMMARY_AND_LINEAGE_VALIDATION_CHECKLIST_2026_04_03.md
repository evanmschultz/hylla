# PROJECT_SUMMARY_AND_LINEAGE_VALIDATION_CHECKLIST_2026_04_03

Date: 2026-04-03

Purpose:
- validate that repo/project/package summary context now matches the intended model
- validate that repo-level markdown docs and artifact metadata persist correctly
- validate that package dependency summaries and project repo-context summaries are visible in real runs
- validate that existing structural and explorer behavior still works after the summary-model changes

## Reset And Reingest

From `/Users/evanschultz/Documents/Code/hylla/hylla/main`:

```bash
./hylla dgraph destroy --name local
./hylla dgraph start --name local
mage build
./hylla
```

Reingest targets:
- `evanmschultz/tillsyn`
- `evanmschultz/hylla`

Recommended modes:
- first pass: `full_enrichment` for `tillsyn`
- second pass: `embeddings_only` or `structural_only` for quick lineage/explorer sanity if needed

## CLI Checks

- `./hylla dgraph list`
  - confirm `local` instance exists and naming/help still makes sense
- inspect/update flow should succeed without repo-doc metadata errors
- if the run fails, record whether the failure is:
  - structural
  - summary prompt/schema
  - embedding
  - budget/config

## MCP / DB Checks

For one ingested repo branch:
- load artifact metadata
  - confirm `readme_markdown` is populated when README exists
  - confirm `top_level_markdown_docs` is populated when top-level markdown docs exist
  - confirm `snapshot_descriptors` and `repo_project_snapshots` still round-trip
- inspect project nodes
  - confirm project rows still exist as versioned code roots
  - confirm helper-package root comments are not the only project identity signal anymore
- inspect package nodes
  - confirm `deps_package` exists where direct package deps exist
- inspect enrichment outputs
  - confirm package summaries exist
  - confirm project summaries exist
  - confirm summary context IDs still look coherent

## Summary Reality Checks

### `tillsyn`

- README/product identity
  - summary should describe `tillsyn` as the Kanban/planning system from the repo docs, not as a package that embeds markdown docs
- project summary inputs
  - confirm README text and top-level markdown docs were present in the repo metadata
  - confirm project summary reflects product/repo identity plus child package summaries
- package summary inputs
  - pick one package with direct `code.depends_on_package`
  - confirm its summary reflects both its own child blocks and relevant direct dependency packages

### `hylla`

- project summary should describe Hylla as the code-graph / ingest / explorer product rather than a helper package
- repo-doc metadata should persist and round-trip
- summary generation should not regress existing package/block summaries

## TUI Checks

- explorer still opens immediately
- artifact/repo browsing still works
- repo metadata detail still renders
- project/package/block detail still renders
- no obvious lag/corruption regressions during structural browsing

### Summary-Specific TUI Checks

- repo metadata detail should show README/top-level markdown metadata fields when present
- project detail should show updated summary text after enrichment
- package detail should show updated summary text after enrichment
- the wrong `tillsyndocs`-style project identity should no longer appear as the project summary

## Regression Checks

- block summaries still complete
- package/project summary copy-forward still works when inputs are unchanged
- inspect duplicate-commit refresh still updates metadata without corrupting lineage
- MCP ingest and local inspect both persist repo-doc metadata

## Failure Notes To Capture

If anything is wrong, record:
- repo
- artifact ref
- snapshot / version / commit
- node id
- raw DB truth
- TUI-visible truth
- expected truth from code
- whether the issue is:
  - structural ingest
  - metadata persistence
  - enrichment input loading
  - prompt construction
  - explorer/TUI rendering
