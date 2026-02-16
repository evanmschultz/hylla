# Planner Meta-Final Response Incident

## Summary

Graph chat is intermittently returning planner/meta text as the final assistant response instead of answering the user.

## Observed Symptoms

- Assistant outputs orchestration text like:
  - `I will answer using the existing tool execution history...`
  - `Use existing tool_execution_history ... no further tool calls required.`
  - `Plan: answer the user identity question ...`
- These responses are shown as successful assistant replies, not errors.
- Follow-up turns degrade because prior assistant meta text is included in conversation history.

## Evidence

- `.hylla/logs/hylla.log:3091` (`2026-02-16T01:57:17-07:00`)
  - Planner returned:
  - `{"action":"final","response":"I will answer using the existing tool execution history (graph.list and repo.list). No additional tool calls are needed.","tool_calls":[]}`
- `.hylla/logs/hylla.log:3115` (`2026-02-16T01:58:31-07:00`)
  - Planner returned:
  - `{"action":"final","response":"Use existing tool_execution_history ...","tool_calls":[]}`
- `.hylla/logs/hylla.log:3145` (`2026-02-16T01:59:06-07:00`)
  - Planner returned:
  - `{"action":"final","response":"Plan: answer the user identity question ...","tool_calls":[]}`

## Root Cause

1. `runMCPToolLoop` accepts `action="final"` responses unless they are rejected by placeholder detection.
   - See: `internal/cli/tui_adapter.go` (planner final handling around lines 768-777).
2. `plannerFinalResponseNeedsRetry` is heuristic/string-pattern based and misses common meta variants.
   - See: `internal/cli/tui_adapter.go` (function starting around line 1616).
   - Missed patterns include:
     - `I will answer ...`
     - `Use existing tool_execution_history ...`
     - `Plan: ...`
     - `No additional tool calls are needed.`
3. Conversation history includes prior assistant outputs, including bad meta-final turns.
   - See: `internal/cli/tui/chat.go` (`buildChatPrompt`, lines ~1284+).
   - This amplifies recurrence once one bad turn is accepted.

## Non-Root-Cause Clarification

- MCP exposure/tool availability is not the primary issue in this incident.
- In the same trace, MCP `tools/call` succeeded before the bad final answer was emitted.

## Impact

- User-visible reliability regression in graph chat.
- Natural-language UX breaks; assistant responds with planning notes instead of answers.
- Multi-turn sessions become increasingly contaminated by meta language.

## Fix Direction (No Code in This Note)

1. Replace heuristic-only placeholder filtering with a stricter final-response acceptance contract.
2. Reject/repair planner finals that are meta/instructional even if `action="final"`.
3. Add explicit tests for rejected final variants like:
   - `I will answer ...`
   - `Use existing tool_execution_history ...`
   - `Plan: ...`
4. Ensure fallback synthesis cannot return planning/instruction text as the user answer.
5. Consider prompt/history hygiene to reduce reinforcement of prior meta responses.

