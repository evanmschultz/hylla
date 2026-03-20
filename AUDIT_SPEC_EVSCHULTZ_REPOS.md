# Hylla Audit Spec: Evan Schultz Repos, Multi-Module Lineage, Cross-Repo Correctness

Start time: 2026-03-19T21:12:00-07:00
Status: active audit specification
Reference baseline:
- [FINDINGS.md](/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS.md)
- [FINDINGS_CROSS_REPO_MULTIMODULE.md](/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS_CROSS_REPO_MULTIMODULE.md)

## Purpose
- Define the next full audit pass over Hylla's live DB and the currently ingested Evan Schultz repositories.
- Expand the prior multi-module findings into a stricter, evidence-backed audit that covers:
  - multi-module correctness
  - cross-module correctness
  - cross-repo correctness
  - historical version/hash lineage correctness
  - canceled/restarted ingest correctness
  - retrieval/LLM correctness for stored graph state
- Drive a future multi-agent audit run that is much more exhaustive than the previous findings pass.

## Important Clarification
- This audit is **multi-module**, not "multimodal".
- The audit must verify that Hylla reflects the ingested source codebases correctly across:
  - modules within one repo
  - artifacts within one source
  - cross-repo imports and edges
  - historical versions and commit hashes
  - canceled and restarted ingests

## Current Target Family
The audit must begin with the repos actually ingested in the current DB and must enumerate them from live DB state before any conclusions are drawn.

Required first-wave repo families:
- `github.com/evanmschultz/hylla-fixture-go`
- `github.com/evanmschultz/hylla-fixture-go-2`
- `github.com/evanmschultz/autent`

Notes:
- `hylla-fixture-go-2` must be treated as a multi-module provider repo.
- `hylla-fixture-go` must be treated as a cross-repo consumer repo.
- `autent` must be treated as a larger single-repo audit target with extra process/cancel/restart scrutiny.
- `autent` currently has a live `artifact.Metadata` row in the DB, but the latest observed `autent@main` run canceled during enrichment; do not assume full completion without verifying process logs and stored enrichment state.
- The audit must not stop at latest refs only; it must enumerate all materially distinct repo/artifact/branch/version/commit lineages currently represented in the DB for these repos.

Confirmed current live artifact metadata inventory at the time this spec was updated:
- `github.com/evanmschultz/hylla-fixture-go@main`
  - `artifact_id = github.com/evanmschultz/hylla-fixture-go`
  - `latest_tag = v0.5.0`
  - `module_version = v0.5.1-0.20260320031246-b345b90f1a88`
  - `git_describe = v0.5.0-3-gb345b90`
  - `ingest_snapshot = 3`
- `github.com/evanmschultz/hylla-fixture-go-2@main`
  - `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
  - `latest_tag = v0.1.0`
  - `module_version = v0.1.1-0.20260202003631-8da40bf8e5ad`
  - `git_describe = 8da40bf`
  - `ingest_snapshot = 2`
- `github.com/evanmschultz/hylla-fixture-go-2/codec@main`
  - `artifact_id = github.com/evanmschultz/hylla-fixture-go-2/codec`
  - `latest_tag = codec/v0.1.0`
  - `module_version = v0.1.0`
  - `git_describe = codec/v0.1.0`
  - `ingest_snapshot = 1`
- `github.com/evanmschultz/hylla-fixture-go-2/x/clock@main`
  - `artifact_id = github.com/evanmschultz/hylla-fixture-go-2/x/clock`
  - `latest_tag = x/clock/v0.1.0`
  - `module_version = v0.1.0`
  - `git_describe = x/clock/v0.1.0`
  - `ingest_snapshot = 1`
- `github.com/evanmschultz/autent@main`
  - `artifact_id = github.com/evanmschultz/autent`
  - `latest_tag = v0.1.1`
  - `latest_release = v0.1.1`
  - `module_version = v0.1.1`
  - `git_describe = v0.1.1-dirty`
  - `ingest_snapshot = 1`

No other artifact metadata rows were confirmed in the live DB during this verification pass.

Important caveats discovered during the active audit:
- The current cloned `hylla-fixture-go-2` `main` head is `3732561123fa806139bde2ac8361aac4544d9e53`, but the live `artifact.Metadata` row for `github.com/evanmschultz/hylla-fixture-go-2@main` currently reports `module_version = v0.1.1-0.20260202003631-8da40bf8e5ad` and `git_describe = 8da40bf`. Treat that as an active mismatch candidate to audit, not as settled correctness.
- The latest observed `autent@main` run in process logs (`inspect-20260320T043501Z`) reached `inspect ingest complete` and then canceled during enrichment. Treat `autent` completeness as an audit question, not an assumption.

## Required Audit Outcomes
The audit must answer all of the following:

1. Source vs artifact correctness
- Is `source_id` correct for every row family?
- Is `artifact_id` correct for every artifact, including nested modules?
- Is `artifact_ref` correct and branch-scoped where expected?

2. Multi-module correctness
- Does each module in `hylla-fixture-go-2` exist as its own artifact?
- Are root, `codec`, and `x/clock` isolated correctly in storage and retrieval?
- Do sibling modules avoid bleed in:
  - keyword search
  - vector search
  - summary retrieval
  - refs/nav

3. Cross-module and cross-repo correctness
- Do consumer nodes/edges in `hylla-fixture-go` point to the correct provider artifacts?
- Are cross-module package/block references attached to the correct provider artifact, not only the correct source repo?
- Are dependency edges and retrieval surfaces aligned with the ingested code?

4. Historical version/hash lineage correctness
- When an older version is ingested after a newer version, are node and edge metadata intervals correct?
- Do unchanged nodes preserve stable IDs while their start/end metadata updates correctly?
- Do changed nodes and changed edges close/reopen correctly across versions and commits?
- Are old and new states preserved distinctly instead of being conflated?
- When the same content is ingested on a different branch, do branch-scoped metadata rows and lineage fields update correctly even when node content does not change?
- Are version/hash/snapshot metadata fields accurate for:
  - projects
  - packages
  - blocks
  - dependency edges

5. Cancel/restart correctness
- When an ingest is canceled, does stored state remain coherent?
- When the ingest is rerun, does it resume or restart cleanly without duplicate/broken lineage?
- Do raw logs, process state, and stored metadata agree about what happened?

6. Retrieval and LLM correctness
- Does retrieval reflect the correct artifact/module/repo/version scope?
- Do vector/summary results stay aligned with the intended artifact?
- Are summaries and retrieval outputs materially correct relative to the ingested codebase?

7. Audit-facing MCP / server / API surface quality
- While doing the DB audit, what friction do the subagents and orchestrator encounter in the current MCP/server/API surface?
- What parts of artifact discovery, repo/ref discovery, lineage inspection, or retrieval verification are more cumbersome than they should be?
- What better API/MCP/server affordances would make this audit materially easier, safer, or more complete?
- These observations must be recorded as separate audit-facing API/UX findings, not mixed into storage-correctness claims.

## Required Subagent Coverage
This audit must use heavy parallelization and repeated independent review.

Minimum required passes:
- For each materially distinct repo/artifact/version/git-hash/module tuple:
  - **at least 3 independent subagent passes**
- For any scope that cross-references another repo or artifact:
  - **at least 5 independent subagent passes**
- For `autent`:
  - **at least 5 independent subagent passes** per materially distinct audited lineage because it is larger and process behavior matters more

These counts are minimums, not ceilings.

Subagent assignment rules:
- Each subagent must own one clearly defined scope.
- Scopes should be disjoint where possible:
  - one repo
  - one artifact
  - one branch
  - one version
  - one commit lineage
  - one process-log lineage
- Cross-repo scopes should be explicitly named as joint scopes, for example:
  - `hylla-fixture-go main -> hylla-fixture-go-2 root`
  - `hylla-fixture-go main -> hylla-fixture-go-2 codec`
  - `hylla-fixture-go main -> hylla-fixture-go-2 x/clock`

## Required Subagent Worklog Rules
Every subagent must maintain its own running work/thinking log in a hidden directory under `worklogs/`.

Required directory pattern:
- `worklogs/.evan-repo-audit/<run-id>/<agent-name>.md`

Required behavior:
- The file must be updated continuously, not only at the end.
- After every meaningful action, the subagent must append/update the log:
  - query run
  - source comparison
  - search result inspection
  - suspected issue
  - disproven issue
  - revised hypothesis
  - new evidence
- If later investigation proves an earlier concern was wrong, the subagent must update its own file to mark that change explicitly.
- Older notes must not be left as stale trash. When a previous suspicion is disproven, clarified, narrowed, or confirmed, the subagent must:
  - mark the old note as superseded, disproven, narrowed, or confirmed
  - link it to the newer evidence
  - update the current status section so a reader can tell the present conclusion without rereading the entire file
- The file should function as a real work/thinking log, not a polished summary.
- All repo clones used during the audit must be created in `.tmp` gitignored locations only.
- The orchestrator must create one shared clone directory per repo/version/tag/hash under a stable `.tmp` path and publish that clone-path manifest to all subagents.
- Subagents must reuse the orchestrator-provided clone paths and must not do their own clone, fetch, checkout, branch switch, or branch mutation work.
- Temporary clones must remain available until every assigned subagent pass and QA pass is finished.
- Temporary clones must be removed only after all agents and QA reviewers are done and the audit evidence pack has been finalized.

Each subagent worklog must include:
- scope owned
- exact repo/artifact/ref/hash being audited
- current hypothesis
- commands/queries run
- evidence captured
- issues confirmed
- issues rejected
- API/MCP/server friction observed during the audit
- concrete suggestions for a better audit-facing API or MCP surface when warranted
- open questions
- next step

## Required Audit Scoring Rubric
Every audited scope must receive an integer score from 1 through 10, with explicit evidence and rationale.

Scoring rules:
- Scores must be integers only.
- Every score must include:
  - short label
  - explanation
  - evidence references
  - whether the scope passes, passes with reservations, or fails

Score meanings:
- `10` = exact match with strong raw DB evidence, source confirmation, and retrieval confirmation; no meaningful defects found
- `9` = functionally correct with only minor non-blocking caveats or documentation gaps
- `8` = mostly correct with limited medium-severity issues that do not materially break correctness
- `7` = mixed; important parts work but there are real correctness gaps that need follow-up
- `6` = significant correctness or retrieval problems; not acceptable as a clean reflection
- `5` = major defects across one or more key audit dimensions
- `4` = severe defects; broad mismatch between DB and ingested source
- `3` = deeply unreliable; multiple dimensions broken or unverified
- `2` = audit target is largely unusable or misleading
- `1` = catastrophic mismatch or complete audit failure

Pass/fail guidance:
- `9-10` = pass
- `7-8` = conditional pass / follow-up required
- `1-6` = fail

The final report must include:
- one score per audited scope
- one overall score per repo family
- one overall score for the complete audit run
- one separate process/TUI ergonomics score where process management behavior is audited

## Required Evidence Standards
Every serious claim in the final findings must cite:
- exact cloned source file refs
- exact MCP/DQL query text
- exact returned DB evidence
- exact process-log evidence when process behavior is involved

The final findings must distinguish:
- confirmed by raw DB evidence
- confirmed by raw process-log evidence
- confirmed by source-only evidence
- still open / blocked by missing ingest state

Do not overclaim completeness.

## Required Hidden Evidence Artifacts
The audit must produce:
1. A new findings document that is self-contained and evidence-backed.
2. A separate evidence appendix with exact MCP/DQL queries and raw returned payloads.
3. A process-log appendix for cancel/restart and ingest-lifecycle evidence.
4. A per-agent hidden worklog file for every subagent.
5. A concise final rollup of:
  - confirmed defects
  - disproven suspicions
  - open questions
  - stale-ingest limitations
  - correct repos/artifacts
  - incorrect repos/artifacts
6. A separate audit-facing API/MCP/server ergonomics section summarizing:
  - friction observed by subagents and the orchestrator
  - current gaps in artifact/repo/ref discovery
  - current gaps in lineage/metadata inspection
  - concrete recommended improvements

## Required Scope Discovery Step
Before assigning detailed comparisons, the audit must enumerate from the live DB:
- every relevant `source_id`
- every relevant `artifact_id`
- every relevant `artifact_ref`
- every relevant branch
- every relevant version marker
- every relevant commit lineage present for:
  - `hylla-fixture-go`
  - `hylla-fixture-go-2`
  - `autent`

The audit must be driven by **what is actually in the DB**, not by repo assumptions alone.

## Required Verification Matrix
For each audited repo/artifact/version/hash lineage, verify:
- `source_id`
- `artifact_id`
- `artifact_ref`
- branch
- branch-scoped metadata and lineage correctness, including cases where the branch changed but node content did not
- version and commit lineage metadata
- project identity
- package identity
- block identity
- duplicate rows
- snapshot / ingest ledger state where relevant
- `code.contains`
- `code.depends_on`
- `code.depends_on_package`
- `deps_stdlib`
- `deps_project`
- `deps_third_party`
- keyword search behavior
- vector search behavior
- summary behavior
- refs/nav behavior
- retrieval bleed across sibling modules/artifacts
- live DB commit/ref alignment with the cloned source repo

## Required Historical-Depth Rule
For every audited repo/artifact/version/hash lineage, the subagents must perform one-up and one-down lineage checks when such neighbors exist in the DB.

Required behavior:
- Start from the current audited lineage.
- Identify:
  - one nearest newer version/tag/commit lineage in the DB, if it exists
  - one nearest older version/tag/commit lineage in the DB, if it exists
- Perform a 50% spot check of nodes across those neighboring lineages.

50% spot-check rule:
- For each required comparison set, check at least 50% of nodes in scope.
- Example:
  - if the comparison set has 31 nodes, check at least 16
- The spot check must cover a representative mix of:
  - projects
  - packages
  - blocks
  - dependency edges where applicable

Required comparison method:
- Use Git diffs between the compared versions/hashes.
- The audit must compare:
  - what changed in Git
  - what changed in stored node/edge metadata
  - what did not change in Git but still needed metadata interval updates

The audit must explicitly verify:
- unchanged nodes retained stable IDs and correct updated lineage metadata
- changed nodes/edges were updated correctly
- removed nodes/edges closed correctly
- newly introduced nodes/edges opened correctly
- branch-only lineage changes created or updated the correct branch-scoped metadata even when Git content did not change
- the DB reflects the Git diff rather than flattening or conflating historical state

If a one-up or one-down lineage does not exist in the DB:
- record that explicitly
- do not invent or infer a comparison that is not present

## Required Multi-Module Checks
For `hylla-fixture-go-2`, verify all of:
- root module artifact
- `codec` module artifact
- `x/clock` module artifact
- correct versioned refs for each
- correct historical behavior if older pre-multi-module or earlier cross-repo provider state exists in the DB

This audit must explicitly test:
- latest multi-module correctness
- older provider-version correctness
- whether ingesting older provider versions after newer ones updates intervals and edges correctly
- whether pre-multi-module and post-multi-module provider state is represented correctly when both exist in the DB
- whether cross-module edges and retrieval behavior remain correct across those historical transitions

## Required Cross-Repo Checks
For `hylla-fixture-go`, verify:
- current pushed consumer commit is represented correctly
- older consumer versions/hashes in the DB are represented correctly
- cross-repo edges to provider artifacts are correct for:
  - root provider module
  - `codec`
  - `x/clock`
- historical version transitions do not break or flatten those edges
- older and newer consumer/provider combinations do not corrupt lineage metadata when both exist in the DB
- cross-repo edges continue to point at the correct provider artifact after older-version ingests are added later

## Required Process / Cancel / Restart Checks
For `autent` and any repo with canceled runs in the logs:
- inspect raw process logs
- verify cancel state
- verify rerun/restart behavior
- verify no broken or duplicate lineage resulted from cancel/restart
- verify logs/TUI distinguish:
  - canceled
  - resumed
  - restarted
  - failed

The audit must separately record:
- storage correctness findings
- process/TUI ergonomics findings

## Smoke Check Requirements
The audit must inspect raw process logs for at least some ingests and verify the expected sequence where applicable:
1. `go dependency prefetch start`
2. `go dependency prefetch complete`
3. `gopls start`

These checks are especially relevant for:
- `hylla-fixture-go` standalone Git ingests
- any historical consumer ingest expected to use published provider tags
- cancel/restart examples where process behavior matters

## New Agent Prompt
Use this prompt for the next audit agent:

```text
You are auditing Hylla’s live DB and code for source/artifact correctness, cross-repo edges, multi-module behavior, historical version/hash lineage correctness, and cancel/restart ingest correctness.

Repository:
- /Users/evanschultz/Documents/Code/hylla/hylla

Required context files to read first:
- /Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS.md
- /Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS_CROSS_REPO_MULTIMODULE.md
- /Users/evanschultz/Documents/Code/hylla/hylla/AUDIT_SPEC_EVSCHULTZ_REPOS.md
- /Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-evidence.md
- /Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-orchestrator.md
- /Users/evanschultz/Documents/Code/hylla/hylla/docs/TEST_FIXTURES.md
- /Users/evanschultz/Documents/Code/hylla/hylla/docs/README_NOTES.md

Current important repo state to account for:
- hylla-fixture-go standalone ingest was fixed to depend on published tagged modules instead of local filesystem replace paths.
- hylla-fixture-go-2 is a multi-module repo and has pushed tags:
  - v0.1.0
  - codec/v0.1.0
  - x/clock/v0.1.0
- hylla-fixture-go pushed fixture commits include the standalone dependency fix on:
  - main
  - fixture/branch-scope
- The current confirmed live DB artifact metadata inventory is:
  - github.com/evanmschultz/hylla-fixture-go@main
    - latest_tag = v0.5.0
    - module_version = v0.5.1-0.20260320031246-b345b90f1a88
    - git_describe = v0.5.0-3-gb345b90
    - ingest_snapshot = 3
  - github.com/evanmschultz/hylla-fixture-go-2@main
    - latest_tag = v0.1.0
    - module_version = v0.1.1-0.20260202003631-8da40bf8e5ad
    - git_describe = 8da40bf
    - ingest_snapshot = 2
  - github.com/evanmschultz/hylla-fixture-go-2/codec@main
    - latest_tag = codec/v0.1.0
    - module_version = v0.1.0
    - git_describe = codec/v0.1.0
    - ingest_snapshot = 1
  - github.com/evanmschultz/hylla-fixture-go-2/x/clock@main
    - latest_tag = x/clock/v0.1.0
    - module_version = v0.1.0
    - git_describe = x/clock/v0.1.0
    - ingest_snapshot = 1
  - github.com/evanmschultz/autent@main
    - latest_tag = v0.1.1
    - latest_release = v0.1.1
    - module_version = v0.1.1
    - git_describe = v0.1.1-dirty
    - ingest_snapshot = 1
- autent currently has a live metadata row in the DB, but the latest observed `autent@main` run canceled during enrichment; do not assume full completion without verifying process logs and stored enrichment state.
- No non-main artifact metadata rows were confirmed during this verification pass; do not assume `fixture/branch-scope` or any other branch-scoped artifact is present unless the audit discovers it from deeper node/lineage queries.
- The current cloned `hylla-fixture-go-2` `main` head is `3732561123fa806139bde2ac8361aac4544d9e53`, but the live `artifact.Metadata` row for `github.com/evanmschultz/hylla-fixture-go-2@main` currently reports `module_version = v0.1.1-0.20260202003631-8da40bf8e5ad` and `git_describe = 8da40bf`; treat that as an active mismatch candidate to audit, not as settled correctness.
- The audit must validate the live DB against the current pushed source state, not against stale assumptions from older findings.

Audit goal:
- Enumerate every relevant repo/artifact/ref/branch/version/commit lineage actually present in the live DB for:
  - github.com/evanmschultz/hylla-fixture-go
  - github.com/evanmschultz/hylla-fixture-go-2
  - github.com/evanmschultz/autent
- Clone every repo currently represented in the live Hylla DB into shared `.tmp` gitignored local directories, with one orchestrator-managed clone directory per repo/version/tag/hash under audit.
- Compare the live DB state against the cloned source repos.
- Verify perfect reflection of the ingested codebases in storage, edges, and retrieval surfaces.

Process requirements:
- Use MCP heavily for the live DB audit.
- Use cloned source repos as the expectation source.
- Do not trust tests alone.
- Do not trust older findings files blindly.
- Keep all repo clones in gitignored local directories only.
- Clone repos into `.tmp` temporary gitignored locations only.
- The main audit orchestrator must create and publish a shared clone-path manifest so every subagent uses the same repo/version/tag/hash directories.
- Subagents must not perform their own clone, fetch, checkout, branch switch, or branch mutation work.
- Keep those shared `.tmp` clone directories until all subagent and QA passes are complete, then remove them after the audit evidence pack is finalized.
- Keep all agent logs and evidence in gitignored markdown files under a hidden directory inside `worklogs/`.
- Every subagent must maintain its own worklog continuously, not just at the end.
- Every subagent must update its worklog after each meaningful investigation step and revise earlier notes if evidence changes the conclusion.
- Every subagent must explicitly supersede or correct earlier notes when later evidence disproves them; stale earlier thoughts must not remain unmarked.
- Every subagent and the orchestrator must note MCP/server/API friction encountered during the audit and propose better audit-facing surfaces when current flows are inefficient or awkward.
- Do not edit code.
- This is an audit and findings pass only.

Required subagent coverage:
- At least 3 independent subagent passes for each materially distinct repo/artifact/version/git-hash/module tuple.
- At least 5 independent subagent passes for scopes that cross-reference repos or artifacts.
- At least 5 independent subagent passes for each materially distinct `autent` audit lineage because the repo is larger and process behavior matters more.

Required hidden worklog path pattern:
- `worklogs/.evan-repo-audit/<run-id>/<agent-name>.md`

Each subagent worklog must include:
- scope owned
- repo/artifact/ref/hash under audit
- query/source comparison steps
- current hypothesis
- issues suspected
- issues disproven
- issues confirmed
- API/MCP/server friction observed during the audit
- concrete suggestions for a better audit-facing API or MCP surface when warranted
- exact evidence references
- next step

Required audit outputs:
1. A new findings document that is evidence-backed and self-contained.
2. A separate evidence appendix with exact MCP/DQL queries and raw result payloads.
3. A process-log appendix for cancel/restart evidence.
4. Per-agent hidden worklog markdown files for every subagent.
5. A final summary of:
   - confirmed defects
   - disproven suspicions
   - open questions
   - stale-ingest limitations
   - correct repos/artifacts
   - incorrect repos/artifacts
6. A scoring table with integer 1-10 scores for each audited scope and one overall score for the run.
7. A separate audit-facing API/MCP/server ergonomics section summarizing:
   - friction observed by subagents and the orchestrator
   - current gaps in artifact/repo/ref discovery
   - current gaps in lineage/metadata inspection
   - concrete recommended improvements

What to verify for each repo/artifact/version/hash lineage:
- source_id correctness
- artifact_id correctness
- artifact_ref correctness
- branch correctness
- branch-scoped metadata correctness even when no node content changed
- version and commit lineage correctness
- project/package/block identity correctness
- duplicate row presence
- snapshot / ingest lineage state where relevant
- code.contains correctness
- code.depends_on correctness
- code.depends_on_package correctness
- deps_third_party correctness
- deps_project correctness
- deps_stdlib correctness
- keyword search behavior
- vector search behavior
- summary behavior
- refs/nav behavior
- whether retrieval leaks across sibling artifacts/modules
- whether live DB state matches the current cloned repo commit/ref
- whether one-up and one-down historical neighbors in the DB preserve correct lineage metadata
- whether 50% spot checks against neighboring versions/hashes agree with the actual Git diff

Special attention:
- For multi-module repos, verify each module as its own artifact.
- For cross-module and cross-repo imports, verify consumer -> provider edges point to the correct provider artifact, not just the correct source repo.
- For hylla-fixture-go-2, verify:
  - root module
  - codec
  - x/clock
  - latest state
  - older version/hash state if present in the DB
- For hylla-fixture-go, verify:
  - current pushed consumer commit
  - older consumer versions/hashes if present
  - cross-repo linkage to root/codec/x/clock
- For any branch-scoped ingest in the DB, verify:
  - branch-specific metadata exists where expected
  - unchanged nodes were still associated with the correct branch lineage
  - branch-specific rows/intervals were created or updated correctly even if content stayed identical
- For autent, verify:
  - stored code identity
  - retrieval behavior
  - cancel/restart process behavior
  - whether restart from canceled ingest worked cleanly

Required historical-depth checks:
- For every audited scope, inspect one newer and one older version/tag/hash in the DB when available.
- Use Git diff between the compared states.
- Perform a 50% spot check of nodes in scope against the diff.
- Verify:
  - unchanged IDs remained stable
  - metadata intervals updated correctly
  - changed nodes/edges changed correctly
  - removed nodes/edges closed correctly
  - new nodes/edges opened correctly
  - branch-only lineage changes produced the correct branch metadata updates even where Git diff showed no node-content changes

Required scoring:
- Score every audited scope on a 1-10 integer scale.
- Include:
  - score
  - explanation
  - evidence refs
  - pass / conditional pass / fail
- Score the final audit run overall as well.

Required process-log review:
- Inspect raw process logs for at least:
  - hylla-fixture-go standalone ingest
  - one historical fixture ingest where applicable
  - autent canceled/restarted ingest
- Confirm where applicable:
  - go dependency prefetch start
  - go dependency prefetch complete
  - gopls start
- Confirm whether canceled/restarted ingests were handled seamlessly and whether the logs/TUI communicate that clearly.

Expected audit style:
- Findings first, ordered by severity.
- Every finding must cite:
  - exact source file refs from the cloned repo
  - exact MCP/DQL query used
  - exact returned DB evidence
  - exact process-log evidence when relevant
- Separate:
  - confirmed by raw DB evidence
  - confirmed by raw process-log evidence
  - confirmed by source only
  - still open / blocked by missing ingest state
- Do not overclaim completeness.

If the audit shows confirmed bugs, stop after the findings and propose a fix plan.
Do not implement fixes until explicit approval is given.
```

## Open Questions To Refine Before Running The Next Audit
- Do we want a hard minimum on how many historical versions per repo must be present before the audit is considered complete, or should the audit be strictly limited to whatever is already in the DB?
- For `autent`, should the five-pass minimum apply per branch as well as per materially distinct version/hash lineage?
- Should the process/TUI ergonomics findings be written into the same final findings document or into a dedicated companion findings file?
- Do we want the next audit run to require an explicit "clean clone + fresh DB" precondition, or is current live DB state sufficient as long as stale-ingest limitations are recorded honestly?
- Should the new audit also require direct verification of unchanged-node interval semantics on one hand-picked representative block/package/project set, even if the DB does not expose all desired version metadata cleanly?
- Should the 50% spot-check rule be applied separately per node class (`project`, `package`, `block`, edge family) or across the combined scope total?
