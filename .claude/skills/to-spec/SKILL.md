---
name: to-spec
description: Use when a conversation has settled what to build and it must become a contract card in Discussions, with no new interview.
---

# to-spec

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**to-spec: synthesise, do not interview.** Turn what this conversation and the code already show into a contract. Do not interview anyone. A gap you cannot fill from the conversation, the board or the code goes under "Further notes" as open. A gap that is a scope choice goes on a `Q:` card.

**to-spec: decided means linked.** A sentence that says something is decided carries a link to the developer's answer and a quote of it. Fill no gap from an agent's summary of his words. Anything else is written as "engineering choice; a verifier may question it", or asked as a question. A contract with a decided line and no link is not ready for a builder. The link is for cases of confusion, to save context: a builder or a verifier who is unsure opens it, and escalates to the contract's writer, orch or the developer instead of guessing.

**to-spec: know the current state.** If you have not explored the code, do it now with the `plan` rule "establish current premises": graphify, then current bytes. Use the glossary cards' terms throughout. Respect the developer's answers on the board for the area.

**to-spec: sketch the test seams.** Name the seams where the feature will be tested. Prefer existing seams. Use the highest seam possible. If a new seam is needed, put it as high as you can. Fewer is better; one is ideal. Check the seams with whoever is shaping the work: in chat if the developer is directing you there, otherwise one complete question on a `Q:` card.

**to-spec: write the contract card.** Create one card in Discussions titled `CONTRACT: <feature>`, with the text below. Link every card, ruling and file you name. It needs no triage. Its next step is to-tickets.

**to-spec: keep it durable.** No file paths as instructions, no line numbers, no code. A file you must name is a titled link. One exception: a prototype snippet that states a decision better than prose (a state machine, a reducer, a schema, a type shape). Put it inside its decision, say it came from a prototype, and trim it to the decision.

### The contract template

```
Problem
The problem as the user meets it.

Solution
The solution as the user sees it.

User stories
A long, numbered list covering every part of the feature:
1. As a <actor>, I want <feature>, so that <benefit>.

Implementation decisions
Modules built or changed, their interfaces, schema changes, API
contracts, specific interactions, architecture choices, the
developer's technical clarifications. New back-end logic goes in
the core, never a client crate.

Testing decisions
What makes a good test here: external behaviour, not internals.
Which modules are tested, at which seam and real tier.
Red first; test only what changed.
Prior art: similar tests already in the code.
Acceptance follows the plan rule "define observable acceptance".

Out of scope
What this contract does not cover.

Further notes
Anything else, including open gaps.
```

Adapted from "to-spec" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
