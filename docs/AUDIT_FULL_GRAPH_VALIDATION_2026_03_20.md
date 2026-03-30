# 2026-03-20 Full Graph Validation Audit

## Goal
Run a fresh post-fix audit after DB reset and reingest so the audit can move past reverse-order metadata failures and spend its time on full graph correctness:
- ingestion accuracy
- source, artifact, and branch metadata accuracy
- historical version and hash lineage accuracy
- graph navigation correctness
- refs correctness
- code block parsing correctness
- summary quality
- retrieval quality
- multi-module separation
- cross-repo dependency visibility

## Inputs
Read these first:
- `/Users/evanschultz/Documents/Code/hylla/hylla/AUDIT_SPEC_EVSCHULTZ_REPOS.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/docs/AUDIT_FIXES_2026_03_20.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/docs/AUDIT_POST_FIX_RERUN_PROMPT_2026_03_20.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS_CROSS_REPO_MULTIMODULE.md`

## Required audit outputs
- `worklogs/.full-graph-audit/<run-id>/FINAL_AUDIT_FINDINGS.md`
- `worklogs/.full-graph-audit/<run-id>/EVIDENCE_APPENDIX.md`
- `worklogs/.full-graph-audit/<run-id>/PROCESS_APPENDIX.md`
- `worklogs/.full-graph-audit/<run-id>/CLONE_MANIFEST.md`
- `worklogs/.full-graph-audit/<run-id>/ORCHESTRATOR.md`
- `worklogs/.full-graph-audit/<run-id>/agents/<agent-name>.md`

## Clone and worklog layout
- Shared clones:
  - `.tmp/full-graph-audit/<run-id>/clones/<repo>/<selector>/`
- Orchestrator worklog:
  - `worklogs/.full-graph-audit/<run-id>/ORCHESTRATOR.md`
- Per-agent worklogs:
  - `worklogs/.full-graph-audit/<run-id>/agents/<agent-name>.md`

## Required first-wave targets
- `github.com/evanmschultz/hylla-fixture-go`
- `github.com/evanmschultz/hylla-fixture-go-2`
- `github.com/evanmschultz/autent`

## Required audit dimensions
For every audited repo, artifact, branch, version, and hash lineage that exists in the live DB:
- source identity accuracy
- artifact identity accuracy
- artifact ref and branch accuracy
- ingest snapshot and version metadata accuracy
- historical interval closure and rollover accuracy
- project, package, and block identity accuracy
- duplicate-row detection
- `code.contains` correctness
- `code.depends_on` correctness
- `code.depends_on_package` correctness
- `deps_stdlib`, `deps_project`, and `deps_third_party` correctness
- graph navigation correctness
- refs correctness
- search and retrieval scoping correctness
- summary quality and summary scoping correctness
- code block parsing correctness
- multi-module artifact separation
- cross-repo provider-target correctness
- process-log and cancel/restart correctness where applicable

## Special post-fix emphasis
Re-check these first:
1. reverse-order historical lineage closure
2. stale artifact metadata cleanup after reruns or cancellations
3. artifact-scoped retrieval leakage
4. cross-artifact package dependency visibility

If those are clean, spend the rest of the audit budget on:
- graph nav quality
- refs quality
- code block parsing quality
- summary quality
- retrieval quality
- module and artifact scoping quality

## Required process model
- This is a mandatory multi-agent audit.
- The orchestrator must not do the full audit solo.
- The orchestrator must:
  - enumerate the actual live DB inventory first
  - create the clone manifest first
  - dispatch subagents before deep investigation begins
  - assign explicit ownership per scope
  - assign QA-oriented passes in addition to investigation passes
  - synthesize and reconcile findings at the end
- Subagents must not do their own clone, fetch, checkout, or branch switching.
- Subagents must reuse orchestrator-provided clone paths.

## Required subagent coverage
- At least 3 independent passes per materially distinct repo/artifact/version/hash/module scope.
- At least 5 independent passes for cross-repo or cross-artifact scopes.
- At least 5 independent passes for each materially distinct `autent` scope.
- At least 1 QA-oriented pass per first-wave scope after the main investigation passes.

## Required scoring
Use 1-10 integer scores.
- `9-10` pass
- `7-8` conditional pass
- `1-6` fail

Every scored scope must include:
- score
- short explanation
- evidence references
- pass, conditional pass, or fail

## Full prompt

You are auditing Hylla’s live DB and code after the 2026-03-20 reverse-order ingest and metadata cleanup fixes.

Repository:
- `/Users/evanschultz/Documents/Code/hylla/hylla`

Read first:
- `/Users/evanschultz/Documents/Code/hylla/hylla/AUDIT_SPEC_EVSCHULTZ_REPOS.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/docs/AUDIT_FIXES_2026_03_20.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/docs/AUDIT_POST_FIX_RERUN_PROMPT_2026_03_20.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS_CROSS_REPO_MULTIMODULE.md`

Execution requirements:
- This is a mandatory multi-agent audit.
- The orchestrator must enumerate the actual live DB inventory first.
- The orchestrator must create the clone manifest first.
- The orchestrator must dispatch subagents before deep repo-by-repo investigation.
- The orchestrator must not do the entire audit solo.
- The orchestrator must assign explicit owners for each first-wave scope and at least one QA-oriented pass per scope.
- Every subagent must keep a running worklog under:
  - `worklogs/.full-graph-audit/<run-id>/agents/<agent-name>.md`
- The orchestrator must keep:
  - `worklogs/.full-graph-audit/<run-id>/ORCHESTRATOR.md`
- Shared clones must live under:
  - `.tmp/full-graph-audit/<run-id>/clones/<repo>/<selector>/`
- Each repo, branch, tag, or hash gets its own clone directory.
- Subagents must reuse orchestrator-provided clone paths and must not do their own checkout or branch switching.
- Subagents must continuously update their worklogs as they investigate.
- If later evidence disproves an earlier suspicion, the subagent must explicitly mark the older note as superseded or disproven.

First-wave repo targets:
- `github.com/evanmschultz/hylla-fixture-go`
- `github.com/evanmschultz/hylla-fixture-go-2`
- `github.com/evanmschultz/autent`

Required first-pass checks:
1. Re-check the old blockers first.
   - historical root lineage closure for reverse-order ingestion
   - stale artifact metadata cleanup after reruns and cancellation
   - artifact-scoped retrieval leaks
   - cross-artifact package dependency visibility

2. If those blockers are fixed, spend the audit budget on the things we should be testing now.
   - graph navigation quality
   - refs quality
   - code block parsing quality
   - summary quality
   - retrieval relevance and artifact scoping
   - multi-module separation
   - cross-repo package dependency visibility
   - ingestion accuracy for project, package, and block nodes
   - metadata accuracy for source, artifact, branch, version, commit, and ingest snapshot state

3. Verify current DB state against current pushed source and current intended ingest set.
   - Do not trust old assumptions.
   - Enumerate the actual live DB inventory first.

4. Use MCP heavily, but record audit-facing API, MCP, and server friction and suggest better audit surfaces.

What to verify for each repo, artifact, branch, version, and hash lineage found in the DB:
- `source_id` correctness
- `artifact_id` correctness
- `artifact_ref` correctness
- branch correctness
- version, commit, and ingest snapshot metadata correctness
- project identity correctness
- package identity correctness
- block identity correctness
- duplicate-row presence
- historical interval closure correctness
- `code.contains` correctness
- `code.depends_on` correctness
- `code.depends_on_package` correctness
- `deps_stdlib`, `deps_project`, and `deps_third_party` correctness
- graph nav correctness
- refs correctness
- keyword search behavior
- vector search behavior
- summary behavior
- retrieval scope and relevance
- code block parsing correctness
- multi-module artifact separation
- cross-repo provider-target correctness
- process-log and cancel/restart correctness where applicable

Graph nav requirements:
- Verify that graph navigation follows the correct artifact, package, and block lineage.
- Verify that nav does not leak across sibling artifacts or modules.
- Verify that nav still works correctly across historical version boundaries.
- Verify that nav results match the cloned source for the audited ref.

Refs requirements:
- Verify inbound and outbound refs for representative packages and blocks.
- Verify that refs point to the correct provider artifact, not merely the correct source repo.
- Verify that refs remain correct across version and branch transitions.

Code block parsing requirements:
- Verify that parsed block boundaries and identities match the cloned source.
- Verify that representative files from each first-wave repo produce the expected block inventory.
- Verify that renamed, removed, and unchanged blocks behave correctly across neighboring versions when present in the DB.

Summary requirements:
- Verify that summaries exist where expected.
- Verify that summaries are scoped to the correct artifact and node.
- Verify that summaries materially describe the underlying code instead of sibling artifacts or stale historical content.

Historical-depth requirements:
- For every audited scope, inspect one newer and one older version, tag, or hash in the DB when available.
- Use `git diff` between the compared states.
- Perform a 50% spot check of nodes in scope.
- Verify:
  - unchanged IDs remained stable
  - metadata intervals updated correctly
  - changed nodes and edges changed correctly
  - removed nodes and edges closed correctly
  - new nodes and edges opened correctly
  - branch-only lineage changes produced the correct branch metadata updates even where content did not change

Required outputs:
- `worklogs/.full-graph-audit/<run-id>/FINAL_AUDIT_FINDINGS.md`
- `worklogs/.full-graph-audit/<run-id>/EVIDENCE_APPENDIX.md`
- `worklogs/.full-graph-audit/<run-id>/PROCESS_APPENDIX.md`
- `worklogs/.full-graph-audit/<run-id>/CLONE_MANIFEST.md`
- `worklogs/.full-graph-audit/<run-id>/ORCHESTRATOR.md`
- per-agent running worklogs under `agents/`

Scoring:
- Use 1-10 integer scores per audited scope and overall.
- `9-10` pass
- `7-8` conditional pass
- `1-6` fail

Expected style:
- Findings first.
- Every finding must cite exact source refs, exact MCP or DQL queries, and exact raw DB or process-log evidence.
- Separate confirmed defects from disproven suspicions and remaining open questions.
- Record API, MCP, and server friction separately from storage-correctness findings.
