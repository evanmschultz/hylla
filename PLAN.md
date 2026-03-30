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
