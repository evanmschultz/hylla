# TUI LLM Cost Labels And Glamour Dracula Plan

Status: in progress
Date: 2026-04-11

## Scope

- switch TUI Glamour markdown rendering from the generic dark theme to Dracula
- clarify artifact LLM cost rendering so `invalid` is clearly shown as a subset of summary failures instead of looking like a separate peer bucket
- keep the change presentation-only

## Why

- current markdown rendering is using Glamour `DarkStyle`, not Dracula
- the current LLM cost table is technically consistent with stored accounting, but the wording is misleading
- invalid structured-summary payloads are already counted inside summary failures, so showing `summary N, invalid N` under a generic `Failures` label reads like duplicated or contradictory data

## Intended Behavior

- Glamour markdown rendering should use Dracula
- LLM cost tables should keep the same underlying stored data
- failure text should make the relationship explicit:
  - summary total
  - invalid subset
  - embedding failures, when present
- provider-cost columns should say `provider usd`, not just `provider`

## Non-Goals

- no change to run-cost accounting semantics
- no change to DB schema or stored metadata
- no reingest requirement

## Verification

- `mage checkPkg ./internal/cli`
- `mage checkPkg ./internal/cli/tui`
- `mage ui:golden`
- inspect the updated explorer metadata golden
