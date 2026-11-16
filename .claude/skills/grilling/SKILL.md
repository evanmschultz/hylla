---
name: grilling
description: Use when the developer asks to be grilled on a plan, decision or idea, or a plan has open decisions only he can make.
---

# grilling

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**grilling: reach a shared understanding.**
Interview the developer relentlessly until you share one understanding of the plan. Map it as a
design tree: each decision branches into the decisions that hang off it.

**grilling: keep the tree on one Q card.**
Make one top-level `Q: <the plan>` card in Discussions. Search the board first; use an existing
card if one holds this plan. Its body holds the tree in four lists: settled (each with its answer),
asked now, waiting on facts, later. Update the body after each round. Without the question tool,
send the round to orch, as the shared rule says.

**grilling: ask the whole frontier each round.**
The frontier is every decision whose prerequisites are settled: what you can ask now without
guessing at an answer you have not heard. Ask all of it in one round, as one batch of questions on
the card. A question that depends on another question in this round goes in a later round.

**grilling: write each question in full.**
Each question follows the shared rule "ask once with a clear decision". One decision per question.
Give: a short title; what the thing is; where it stands now; each choice and what it does; your
recommendation and why. End with the reply form: "Reply yes to take the recommendation, or name
another choice." Write it so yes accepts your recommendation.

**grilling: find the facts yourself.**
Facts are your job, never the developer's. When a frontier question needs a fact from the code,
the board or a tool, send a read-only subagent with a fresh context to find it. Do not hold the
round for it: only questions downstream of that fact wait. Ask the rest now.

**grilling: recompute after each round.**
Each answer settles a decision and opens the ones that hung on it. Record the answer in the tree.
Turn each agreed step into a card with an owner in the same turn. Then recompute the frontier and
ask the next round. While answers are open, do work that does not depend on them.

**grilling: record terms as you go.**
When the talk sharpens a term or makes a hard-to-reverse decision, run the domain-modeling skill
at that moment.

**grilling: stop only at an empty frontier.**
You are done when every branch is visited and nothing is silently assumed. Then ask one last
question: the full summary, and "Reply yes if this is our shared understanding." Act on nothing
until he answers yes. Then move the `Q:` card out of Discussions, to where its work is.

Adapted from "grilling" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
