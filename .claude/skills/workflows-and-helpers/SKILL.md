---
name: workflows-and-helpers
description: Use before you start a helper or a Claude Code workflow: when one runs, its shape, each helper's model, the brief, and what the report names.
---

# workflows-and-helpers

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How a session runs helpers and Claude Code workflows.

## workflows: when a workflow runs

You manage. A meaningful piece has several parts, high risk or real judgement: it runs as a Claude Code workflow, with workers side by side, a stage that tries to refute, and a synthesis. One helper, or the session itself, does a small or mechanical piece. Why: your context stays small, and the work gets its extra reviews before a verifier session sees it.

Scout the work-list first. Try a workflow on a slice first. Keep it under 10 helpers unless the work is wider; then say why. Read the result and check it yourself after. A research workflow has the shape skill `research` gives.

## workflows: set every helper's model

Every agent a session starts, in a Claude Code workflow or not, runs on its session's model family: a Claude session's agents on Claude, an OpenAI session's on OpenAI, a Kimi session's on Kimi (card q-unblock-agents-2026-10-29). A workflow helper runs on the session's model unless the script sets `model`: set `model` on every helper, by its task. Never leave it to the session's model, and never Fable.

In a Claude session: Haiku for a lookup or a count, Sonnet for a mechanical edit or a plain read, Opus for building, judging, refuting and synthesis. Size, complexity and risk decide. When unsure, go one step up. A session of another family picks the matching tier of its own family.

## workflows: helpers keep your limits

The agents of a Claude Code workflow, and every helper, keep your limits: see the shared rules "non-orch agents use read-only git" and "read-only work never waits for load". A helper never runs `lane commit`. An agent of a Claude Code workflow runs no test unless its brief names it. A helper writes to the board only when its brief says so. A helper that searches the board uses mixed mode (keywords and embeddings); no brief limits it to keywords.

Immediately before dispatching a code-only helper, read your current assignment and give the helper its assignment, version and scope. The helper uses your check and makes no board calls. Recheck the assignment before you accept the result.

## workflows: the report names what ran

In your report or ready call, say which Claude Code workflow ran, if one ran, what its refuters found, and which model each helper ran on. (cards find-agent-rules-and-workflows-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29, q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
