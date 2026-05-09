# Mage And Laslig Follow-Up Plan

This plan tracks the remaining work that should happen after the current
Mage/CI migration lands. It is intentionally limited to follow-up tasks, not
the work already completed on this branch.

## 1. Finish The Non-TUI `laslig` CLI Migration

- Move human-facing non-TUI command output onto `laslig` in:
  - `internal/cli/update.go`
  - `internal/cli/llm_config.go`
  - new artifact/run history query surfaces
  - shared terminal-facing error/report surfaces in `internal/cli/errors.go`
    and `internal/cli/runner.go`
- Treat this as a standing requirement for future non-TUI commands too:
  - final metadata summaries should not be plain `fmt` dumps,
  - list/detail inspection commands should render stable `laslig` tables or records,
  - and final verification should confirm the styled and plain-terminal paths both stay readable.
- Keep these out of scope for direct `laslig` replacement:
  - Bubble Tea / Lip Gloss TUI rendering
  - MCP protocol JSON responses
  - logger output and structured logs

## 2. Polish Mage Output Further

- Decide whether stage headers should stay with the current lightweight
  `Section()` rendering or move to a louder `Notice()` / `Panel()` treatment.
- Review `mage dev` and `mage inspect` output for any remaining raw shell-style
  command leakage.
- Remove the old `mage run` wrapper and keep the contributor workflow explicit:
  `mage build` followed by `./hylla`.
- Decide whether the public surface should grow a compatibility alias such as
  `mage test`, or whether the current small `check`-centric surface is the
  intended long-term contract.

## 3. Tighten CI And Live-Lane Maintenance

- Factor the duplicated generated CI config in `.github/workflows/ci.yml` into a
  smaller reusable shape if GitHub Actions ergonomics allow it cleanly.
- Review the changed-file detector after a few real PRs and widen or narrow the
  provider/MCP path sets based on observed misses and false positives.
- Decide whether additional provider secrets should drive more conditional live
  lanes later.

## 4. Harden Local Embedding Diagnostics

- Add field-level embedding diagnostics so failures identify whether the bad
  input came from `summary`, `content`, or `docstring`.
- Add finite-value validation for returned embedding vectors before they are
  persisted or combined.
- Re-evaluate whether local defaults or examples should avoid
  `qwen3-embedding:8b` until Ollama/model behavior is proven stable.

## 5. Fix MCP Runtime Gaps

- Investigate why some Hylla MCP graph/runtime surfaces are inconsistent in
  Codex sessions:
  - graph list and DQL querying work,
  - but higher-level node/resource-style discovery was not sufficient for this
    cost-tracking pass.
- Decide whether artifact metadata inspection should live behind a dedicated MCP
  query/tool instead of requiring ad-hoc DQL.
- Verify future cost-tracking work through MCP first and treat gaps there as a
  product bug, not just an operator inconvenience.
- The dedicated artifact metadata MCP surface has landed; keep validating that
  it exposes both:
  - latest-run totals for the active artifact branch,
  - lineage totals for the artifact branch across every tracked run currently
    persisted in Hylla.
- Re-check Codex-session MCP exposure after each cost slice so the server's
  higher-level metadata/query surfaces stay visible without falling back to raw
  DQL.
- Keep runtime-registry hygiene under validation too:
  - stale dead MCP endpoints must be pruned from `.hylla/runtime/mcp_instances.json`,
  - and stale dead external inspect/update rows must be pruned from
    `.hylla/runtime/inspect_instances.json`
    so the TUI cannot drift into showing dead runtime state after crashes or
    abrupt shutdowns.

## 6. Extend Cost Tracking Beyond Rollups

- Persist durable per-call LLM accounting only after the latest-run and lineage
  rollups are proven stable in live ingest/update flows.
- If per-call persistence is added later, model it as a dedicated graph type
  instead of overloading `artifact.Metadata`.
- Surface latest-run and lineage cost summaries in inspect and MCP responses in
  a stable, human-readable shape.
- Persist enough call-level metadata to answer operator questions without
  reconstructing from logs:
  - `artifact_ref`
  - `run_id`
  - operation kind
  - provider and provider registry ref
  - requested and reported model
  - request id when available
  - token usage totals
  - estimated / provider-reported / reconciled cost fields
  - target node ids and dominant target node type
  - recorded timestamp
- Keep latest-run and lineage rollups as the fast overview, but make the
  durable call ledger the long-lived source of truth for detailed audits.
- Model the call ledger so it can remain as audit history even when ordinary
  branch-lineage data is removed from active artifact storage.
- Add cost-aware completion logging for successful embedding and enrichment
  runs, including enough metadata to confirm:
  - run id
  - provider/model
  - call counts
  - token totals
  - latest-run cost totals
- Include cost source and pricing provenance in those completion logs when
  available so operators can distinguish provider-reported values from local
  estimates.
- Surface a compact cost summary in the compact TUI process log display so
  operators can see run-level token/cost outcomes without leaving the log pane.
- Preserve room for a later repo-wide audit view that can summarize costs across
  all runs even after individual branch lineages are removed from active
  artifact metadata.

## 7. Surface MCP-Triggered Ingest In TUI

- CLI-started inspect runs, CLI-started update runs, and MCP-started ingest
  runs now attach into the TUI through the shared external inspect/update
  runtime registry. Keep verifying that all three entrypoints remain visible as
  first-class process rows.
- Attached external MCP servers now consume `hylla.task.progress` directly and
  write task-driven progress/status updates into the shared external
  inspect/update runtime registry, so MCP-started ingest rows can update in the
  TUI without depending only on file-backed logs.
- Preserve and validate unified process visibility so ingest/update work appears
  in the TUI whether it was started:
  - from the TUI itself,
  - from the CLI outside the TUI,
  - or through the MCP server.
- Keep validating fresh-session process visibility rules too:
  - a newly started TUI must not immediately populate the process pane with
    completed external runs that finished before that TUI session began,
  - even when those terminal runs still exist in the runtime registry on disk,
  - and a newly started TUI should only auto-attach external inspect/update
    rows that were created during that session instead of replaying pre-session
    process history,
  - and the manage-processes modal must remain bounded and usable instead of
    expanding with pre-session history.
- Keep TUI process-pane scope explicit too:
  - raw workspace/application logs should not render as a process row,
  - and synthetic example/test runtime rows such as `example.com/repo` must
    never surface in the pane even if they somehow land on disk.
- Preserve stable run identity in the TUI process list and compact log view so
  externally started runs can be correlated with later cost summaries.
- The remaining TUI/process gap is process-log history hygiene for external and
  restarted runs:
  - today per-process log files are opened in append mode,
  - while ids such as `inspect-03` are reused across TUI sessions,
  - which can mix older full-enrichment lines into a later embeddings-only view,
  - so process rows need either stable globally unique ids, log truncation on
    fresh run start, or a run-scoped log path strategy.

## 8. Design Inspect / CLI Cost UX Before Finalizing It

- Do not finalize richer inspect / CLI cost presentation without explicit
  operator consensus on the desired shape.
- When the ledger and MCP/TUI plumbing are ready, pause and review concrete UX
  options for:
  - where latest-run totals should appear,
  - when lineage totals should appear,
  - whether per-call detail belongs inline or behind a separate detailed view,
  - and how much provider/model detail should be shown by default.
- The required destination surfaces for that discussion are now explicit:
  - graph explorer metadata/details,
  - final `inspect` / `update` CLI summaries,
  - historical run lookup by `run_id`,
  - repo/lineage history listing,
  - and any durable MCP helper that backs those operator views.
- Keep the structural-summary policy discussion explicit too:
  - after canonical package identity normalization, the repo-root Mage package
    now appears as the canonical package `github.com/evanmschultz/hylla`
    instead of leaking as `command-line-arguments`,
  - decide whether project summaries should continue to include that canonical
    root tooling package as an ordinary project child,
  - or whether project-summary context should exclude root tooling-only
    packages while still keeping them in structural graph truth,
  - and make that a deliberate product-policy decision rather than an
    incidental side effect of package-identity fixes.
- Keep the direct-external-dependency policy discussion explicit too:
  - raw block external dependencies are now intentionally direct-body-only,
  - helper blocks carry their own external package ids,
  - and cross-repo lookup/resolution should remain a client concern that starts
    from those direct stored ids rather than a server-side transitive-expansion
    feature,
  - so any future convenience behavior here should be reviewed as a separate
    product decision instead of widening raw dependency truth again.
- Keep the node-detail section ordering discussion explicit too:
  - today the loaded explorer node-detail renderer promotes scalar metadata
    ahead of the summary, so the first thing operators see is the metadata
    table instead of the node summary,
  - decide whether the explorer node-detail view should always render
    `Summary` first, then `Docstring` / `Code`, and move metadata lower in the
    inspector,
  - and, if that becomes the product decision, apply it consistently across
    loaded, pending, and cold node-detail states with updated TUI golden
    coverage so the ordering stays stable.
- Keep the multi-endpoint local graph discussion explicit too:
  - today the TUI explorer rebuilds its graph registry from config and MCP
    graph selection, so overriding only `HYLLA_DGRAPH_ADDR` is not enough to
    browse a second local Dgraph instance when `[graphs.local]` is still pinned
    to the original address,
  - make local multi-instance comparison a first-class workflow instead of a
    config-file workaround,
  - add explicit explorer/runtime support for multiple named local Dgraph
    endpoints such as `local` and `compare`,
  - make the TUI process and explorer surfaces select those endpoints by graph
    identity instead of silently collapsing them back to `local`,
  - keep ingest/update, MCP, and explorer graph selection aligned so the same
    named graph target means the same backend everywhere,
  - and ship that with end-to-end TUI coverage proving a second configured or
    runtime-discovered local Dgraph endpoint can be browsed without editing the
    main config or reassigning `graphs.local`.

## 9. Rebuild The DB And Revalidate End-To-End

- After all remaining cost-tracking and TUI/MCP slices land, enter one final
  confirmation phase:
  - clear the DB,
  - reingest from scratch,
  - and prove the rebuilt environment reflects the full tracked history under
    the new identity and cost-tracking rules.
- Re-run the validation during that final confirmation phase:
  - confirm bare-repo local ingest no longer routes dirty-worktree checks
    through `git status --porcelain`,
  - confirm durable per-call ledger rows exist,
  - confirm latest-run totals match the final ingest/update execution,
  - confirm lineage totals match the full tracked history from the reset
    forward,
  - confirm graph explorer metadata/details show the expected cost rollups,
  - confirm CLI success output shows the final run metadata and cost summary

## 10. Add Compatibility-Version Analysis And Recovery

- Separate declared language/runtime version from Hylla's effective analysis
  version when a repository declares a version that is too old for the code it
  actually uses.
- For Go first:
  - detect stdlib/API-too-new issues relative to the declared `go.mod` version,
    including explicit `stdversion`-style checks instead of assuming compile
    success is sufficient,
  - record structured compatibility findings in metadata,
  - log clear warnings during ingest,
  - probe upward to the earliest compatible analysis toolchain only when
    needed for successful structural/doc analysis,
  - use that effective toolchain consistently across structural analysis, LSP
    bootstrap/config, and stdlib doc extraction when recovery is required,
  - and keep third-party dependency resolution grounded in the repository's
    actual module graph instead of arbitrary installed package versions.
- Preserve the distinction in metadata:
  - declared version,
  - effective analysis version used by Hylla,
  - minimum compatible version found,
  - issue details and evidence,
  - and clear upgrade/fix recommendations for the repository owner.
- Use the effective analysis toolchain for external stdlib doc extraction when
  recovery was required; do not silently rewrite the repo's declared version.
- Persist compatibility findings in repo/project metadata as structured issues so
  later CLI/TUI/MCP surfaces can show:
  - what was declared,
  - what Hylla actually had to use,
  - the earliest compatible version found,
  - and what should be changed in the repo.
- Generalize this later with a shared framework plus language-specific
  hardening for ecosystems such as Python and C, where dependency/runtime
  compatibility drift is more chaotic and may require different probing,
  warning, and recovery rules.
    through `laslig`,
  - confirm historical run lookup can retrieve old run data by `run_id`,
  - confirm repo/lineage history listing works without raw DQL,
  - confirm local-path and remote-URL ingests converge on the same canonical
    GitHub artifact identity when they refer to the same repo and branch,
  - confirm the concrete fork-validation scenario works in both directions for
    the maintained `fantasy` fork:
    - remote ingest from `github.com/evanmschultz/fantasy` on
      `feature-embeddings`,
    - local update from
      `/Users/evanschultz/Documents/Code/third_party/fantasy`,
    - repeated across multiple commits in both remote-first and local-first
      orders,
    - while always converging on the fork lineage for
      `github.com/evanmschultz/fantasy@feature-embeddings`,
  - and never drifting to `github.com/charmbracelet/fantasy` unless the
      source remote itself actually points there,
  - and once the upstream `charm.land/fantasy` PR is accepted and released,
    switch Hylla back from the temporary fork override to the upstream module
    path so versioned `go install ...@tag` works without a `replace` directive
    in `go.mod`,
  - confirm bare-root local sources resolve canonical Git metadata from the
    bare repo root itself (for example `git -C /.../tillsyn`), derive origin
    identity from that bare root, materialize the requested branch snapshot for
    ingest, and do not fork lineage through a visible child checkout path such
    as `/.../tillsyn/main`,
  - confirm the same bare-root resolution works for a structural-only ingest
    against a real bare repo path such as `/Users/evanschultz/Documents/Code/hylla/laslig`,
    including branch discovery/materialization from the bare repo metadata
    rather than a child checkout path,
  - confirm a locally cloned upstream-owned repo still converges correctly when
    its `origin` points at the upstream GitHub repo:
    - clone `github.com/charmbracelet/fang`,
    - ingest/update from the remote URL,
    - then ingest/update from the local clone path,
    - and confirm both converge on `github.com/charmbracelet/fang@<branch>`
      instead of forking to a local-path artifact id,
  - confirm nested local module ingests remain distinguishable by canonical
    source-relative subpath instead of forking root repo lineages,
  - confirm MCP overview surfaces expose the same totals without raw DQL,
  - confirm the TUI shows the intended process/cost information,
  - confirm logs contain the expected latest-run cost summary,
  - confirm every affected command path supports `h`, `help`, `-h`, and
    `--help` with realistic examples and no stray runtime startup noise.

## 10. Canonicalize Local And Remote Artifact Identity

- Keep local and remote ingests on the same lineage whenever a canonical GitHub
  remote identity is available.
- For GitHub-backed local repos, canonical artifact ids should use:
  - `source_id` for the source-root artifact,
  - `source_id + artifact_subpath` for nested module artifacts,
  - not the raw local directory basename,
  - and not stale `go.mod` owner/repo prefixes when they differ from the live
    Git remote.
- The concrete nested-module shape should match the existing test-driven
  examples:
  - `github.com/charmbracelet/fang/codec`
  - `github.com/acme/project/codec`
  - `github.com/acme/project/x/clock`
- Verify both ingest directions hit the same lineage key:
  - start from remote and update from local,
  - start from local and update from remote.
- After the code-side canonicalization lands, decide whether Hylla needs a
  one-time artifact-id migration or operator cleanup flow for already-split
  lineages currently stored in the DB, such as:
  - `hylla-main` vs `github.com/evanmschultz/hylla`
  - `tillsyn` / `github.com/hylla/tillsyn` vs `github.com/evanmschultz/tillsyn`
- Keep the non-GitHub / no-remote fallback policy explicit:
  - when no canonical remote can be derived, fall back to module path when
    possible,
  - otherwise fall back to the local path basename as the last resort.

## 11. Add Source-Aware Update Choice For Local Vs Remote

- Extend `update`, MCP-driven update planning, and the TUI update flow so they
  compare the stored lineage source, the tracked remote branch head, and any
  supplied local checkout HEAD before selecting the next target.
- When a lineage was previously driven from a remote source but a supplied
  local checkout is ahead, require an explicit operator choice instead of
  silently preferring one side:
  - use local HEAD,
  - stay on the remote head,
  - choose an explicit ref/commit,
  - or cancel.
- Keep that same choice model visible across every operator surface:
  - non-TUI CLI,
  - MCP update planning,
  - and the TUI update flow.
- Treat the maintained fantasy fork as the concrete proving case:
  - remote source `github.com/evanmschultz/fantasy` on
    `feature-embeddings`,
  - local source `/Users/evanschultz/Documents/Code/third_party/fantasy`,
  - and explicit confirmation when local is ahead of the previously tracked
    remote branch.
- Release/install follow-up for this fork:
  - keep the temporary fork-based dependency only until the upstream
    `charm.land/fantasy` PR is accepted and released,
  - then remove the `replace charm.land/fantasy => github.com/evanmschultz/fantasy ...`
    override from `go.mod`,
  - move Hylla back to the upstream `charm.land/fantasy` dependency,
  - re-verify that `go install github.com/evanmschultz/hylla/cmd/hylla@<tag>`
    works as the public stable install path,
  - and before MVP release, fix stable home bootstrap so new stable installs
    seed `~/.hylla/config.toml` from the intended tracked dogfood config source
    instead of only relying on the current generic embedded template path.
- Landed implementation details:
  - `hylla update` now exposes `--source-dir` and `--source-choice auto|remote|local`
  - dry-run and execution both surface the selected local-vs-remote decision
  - the TUI update picker now exposes the same decision through the `s` source shortcut
  - the same shared source-choice preparation path is used before the actual update execution
- Remaining validation for this slice belongs in the final end-to-end phase:
  - remote-first then local-second against `github.com/evanmschultz/fantasy@feature-embeddings`
  - local-first then remote-second against that same lineage
  - explicit confirmation that a local checkout ahead of the tracked remote requires an operator decision instead of silently drifting
- Architectural follow-up:
  - branch/tag/commit source resolution should not keep living separately in
    CLI handlers and TUI screens,
  - move the shared source-selection and repo-introspection logic into
    runtime/server-level operations that both CLI and TUI call,
  - and treat new duplicated CLI/TUI source-planning logic as a bug until that
    refactor lands.
- Execution/progress-model follow-up:
  - `update` and `inspect` are supposed to share the same execution path and
    the same progress/logging model,
  - the only intended product difference is that `update` can batch selected
    repo/branch project targets instead of forcing one inspect at a time,
  - restore the same parent/child batch execution semantics that inspect uses,
  - restore the same aggregate progress logging shape:
    `finished/failed/stopped/running/total`,
  - and treat any update-only execution/logging path that makes batch updates
    dramatically slower or less observable than inspect as a bug to remove.

## 12. Restore TUI Presentation Boundaries

- Keep non-TUI CLI rendering out of TUI-consumed process logs and panes.
- In particular:
  - final `laslig` inspect/update completion summaries must remain a direct CLI
    concern,
  - they must not be mirrored into process log files that the TUI renders,
  - and Bubble Tea views must consume structured runtime state instead of
    replayed CLI presentation output.
- External inspect/update attachment should remain bounded to structured
  runtime/process state:
  - running/stopping/completed/error lifecycle,
  - concise progress summaries,
  - explicit result metadata captured as data,
  - not arbitrary terminal-rendered summaries.
- The current immediate safety rule:
  - suppress final non-TUI inspect completion summaries for TUI-managed and
    externally attached runtime flows,
  - and keep the history/graph-explorer surfaces as the source of truth for
    post-run cost metadata until the deeper refactor lands.
