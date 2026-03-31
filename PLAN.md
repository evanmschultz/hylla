# Mage And Laslig Follow-Up Plan

This plan tracks the remaining work that should happen after the current
Mage/CI migration lands. It is intentionally limited to follow-up tasks, not
the work already completed on this branch.

## 1. Finish The Non-TUI `laslig` CLI Migration

- Move human-facing non-TUI command output onto `laslig` in:
  - `internal/cli/update.go`
  - `internal/cli/llm_config.go`
  - shared terminal-facing error/report surfaces in `internal/cli/errors.go`
    and `internal/cli/runner.go`
- Keep these out of scope for direct `laslig` replacement:
  - Bubble Tea / Lip Gloss TUI rendering
  - MCP protocol JSON responses
  - logger output and structured logs

## 2. Polish Mage Output Further

- Decide whether stage headers should stay with the current lightweight
  `Section()` rendering or move to a louder `Notice()` / `Panel()` treatment.
- Review `mage run`, `mage dev`, and `mage inspect` output for any remaining raw
  shell-style command leakage.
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

- Add a first-class MCP surface for artifact metadata rollups so operators do
  not need raw DQL just to inspect enrichment status, latest-run cost, or
  lineage cost.
- Investigate why some Hylla MCP graph/runtime surfaces are inconsistent in
  Codex sessions:
  - graph list and DQL querying work,
  - but higher-level node/resource-style discovery was not sufficient for this
    cost-tracking pass.
- Decide whether artifact metadata inspection should live behind a dedicated MCP
  query/tool instead of requiring ad-hoc DQL.
- Verify future cost-tracking work through MCP first and treat gaps there as a
  product bug, not just an operator inconvenience.

## 6. Extend Cost Tracking Beyond Rollups

- Persist durable per-call LLM accounting only after the latest-run and lineage
  rollups are proven stable in live ingest/update flows.
- If per-call persistence is added later, model it as a dedicated graph type
  instead of overloading `artifact.Metadata`.
- Surface latest-run and lineage cost summaries in inspect and MCP responses in
  a stable, human-readable shape.

## 7. Surface MCP-Triggered Ingest In TUI

- Teach the TUI to consume `hylla.task.progress` and represent MCP-triggered
  ingest/update work as first-class process rows instead of leaving it buried in
  workspace or MCP server logs.
- Until that lands, treat MCP-driven updates as an operator-run workflow outside
  the TUI process list and do not assume the TUI will expose their progress.
