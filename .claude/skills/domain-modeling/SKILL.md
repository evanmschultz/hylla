---
name: domain-modeling
description: Use when a design talk sharpens, challenges or adds a domain term, or makes a decision that is hard to reverse and worth a ruling.
---

# domain-modeling

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**domain-modeling: change the model, not just read it.**
Use this skill when you change the domain model as you design: test terms, invent edge cases, and
write terms and decisions down the moment they settle. To only use the glossary's words, read the
glossary; that needs no skill.

**domain-modeling: find the glossary.**
The glossary is the pinned glossary index card. It lists each group and the bare names of its
terms. Each group is a sub-card. Find which group the topic belongs to. If that is unclear, ask
the developer.

**domain-modeling: challenge a clash at once.**
When the developer uses a term in a way that clashes with the glossary, say so then. For example:
"The glossary says a lane is X, but you seem to mean Y. Which is it?"

**domain-modeling: sharpen fuzzy words.**
When a word is vague or carries two meanings, propose one precise term. For example: "By 'session'
do you mean the agent session or the session daemon? Those are different things."

**domain-modeling: test with scenarios.**
When the talk turns to how concepts relate, invent concrete edge cases. Make the boundary between
two concepts exact.

**domain-modeling: check the code agrees.**
When the developer says how something works, find the code with graphify, then read the current
bytes. If they disagree, say so: "The code archives the whole card, but you said a part can be
archived. Which is right?"

**domain-modeling: write each term as it settles.**
When a term settles, edit its group sub-card at once. If its group has no sub-card yet, make one
and add its name to the index card. Format:

- `**Term**`: one or two sentences on what it is, not what it does.
- `Avoid: other words for it`.

Be opinionated: one word per concept. Add only terms of this project, never general programming
words. A term lives in one place. Keep the index card's list of bare names in step. A group past
about 40 terms splits. A term that is linked often gets its own card.

**domain-modeling: keep the glossary a glossary.**
No implementation detail, no spec, no decision, no scratch notes on a glossary card.

**domain-modeling: propose a ruling sparingly.**
Propose a decision record only when all three hold:

1. Hard to reverse: changing your mind later costs real work.
2. Surprising without context: a later reader would ask "why this way?"
3. A real trade-off: there were real alternatives, and one was chosen for reasons.

If one is missing, write none. Kinds that qualify: the shape of the system; how parts talk to each
other; a technology choice with lock-in; a boundary or scope choice, including an explicit no; a
deliberate turn from the obvious path; a limit the code does not show; a rejected alternative
whose rejection is not obvious.

**domain-modeling: record a ruling.**
Put the decision to the developer as a full-form question (shared rule "ask once with a clear
decision"). On his yes, make a ruling card: title `ruling: <decision>`, body one to three
sentences (context, decision, why) with his words quoted. Add rejected options or consequences
only when a reader needs them. Record the ruling on its card and link the developer's answer. If
it replaces an earlier ruling, the card links that ruling.

Adapted from "domain-modeling" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
