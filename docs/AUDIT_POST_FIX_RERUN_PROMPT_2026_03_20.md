# 2026-03-20 Post-Fix Audit Rerun Prompt

You are auditing Hylla's live DB and code after the 2026-03-20 reverse-order ingest and metadata cleanup fixes.

Repository:
- `/Users/evanschultz/Documents/Code/hylla/hylla`

Read first:
- `/Users/evanschultz/Documents/Code/hylla/hylla/AUDIT_SPEC_EVSCHULTZ_REPOS.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/docs/AUDIT_FIXES_2026_03_20.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-20-audit-fix-plan.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS.md`
- `/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS_CROSS_REPO_MULTIMODULE.md`

Execution requirements:
- This is a mandatory multi-agent audit.
- The orchestrator must create the clone manifest first.
- The orchestrator must dispatch subagents before deep repo-by-repo investigation.
- The orchestrator must not do the entire audit solo.
- The orchestrator must assign explicit owners for each first-wave scope and at least one QA-oriented pass per scope.
- Every subagent must keep a running worklog under:
  - `worklogs/.post-fix-db-audit/<run-id>/agents/<agent-name>.md`
- The orchestrator must keep:
  - `worklogs/.post-fix-db-audit/<run-id>/ORCHESTRATOR.md`
- Shared clones must live under:
  - `.tmp/post-fix-db-audit/<run-id>/clones/<repo>/<selector>/`
- Each repo, branch, tag, or hash gets its own clone directory.
- Subagents must reuse orchestrator-provided clone paths and must not do their own checkout or branch switching.

First-wave repo targets:
- `github.com/evanmschultz/hylla-fixture-go`
- `github.com/evanmschultz/hylla-fixture-go-2`
- `github.com/evanmschultz/autent`

Required checks:
1. Re-check the old blockers first.
   - historical root lineage closure for reverse-order ingestion
   - stale artifact metadata cleanup after reruns and cancellation
   - artifact-scoped retrieval leaks
   - cross-artifact package dependency visibility

2. If those blockers are fixed, spend the audit budget on the things we should be testing now.
   - summary quality
   - code block parsing quality
   - nav behavior
   - refs behavior
   - retrieval relevance and artifact scoping
   - multi-module separation
   - cross-repo package dependency visibility

3. Verify current DB state against current pushed source and current intended ingest set.
   - Do not trust old assumptions.
   - Enumerate the actual live DB inventory first.

4. Use MCP heavily, but record audit-facing API, MCP, and server friction and suggest better audit surfaces.

Required outputs:
- `worklogs/.post-fix-db-audit/<run-id>/FINAL_AUDIT_FINDINGS.md`
- `worklogs/.post-fix-db-audit/<run-id>/EVIDENCE_APPENDIX.md`
- `worklogs/.post-fix-db-audit/<run-id>/PROCESS_APPENDIX.md`
- `worklogs/.post-fix-db-audit/<run-id>/CLONE_MANIFEST.md`
- `worklogs/.post-fix-db-audit/<run-id>/ORCHESTRATOR.md`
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
