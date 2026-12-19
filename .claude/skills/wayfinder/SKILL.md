---
name: wayfinder
description: When an idea is too big for one session and the way to its end is not visible; plans it as a map of decisions on the board.
---

# wayfinder

Owner: orch and planner. Type: skill. This file is its only home: edit it here. It grants no
authority; the shared constitution and your role's limits still apply.

## When and what

Use it when an idea is too big for one session and the way to its end is not visible. Wayfinding
finds the way; it does not build. Each ticket resolves a decision. The map is done when nothing is
left to decide before someone goes and does the work. The pull to just do the work is the sign that
the map's edge is reached: hand off. A map's Notes may say that execution is part of it; without
that, produce decisions, not deliverables.

## Clean first

Before the first question to the developer: read the cards the idea covers against the whole board and the code. Settle from the developer's own answers what he already answered, link each answer, and do not ask it again. Ask what is left with the board's and the code's state said in the question.

## Words

- A **card** is the thing on the board.
- A **ticket** is a role a card plays in a map: one child card that holds one question.

## The map is one parent card

Title: `MAP: <the destination in a few words>`. Its text has five sections and nothing else:

- **Destination:** what reaching the end looks like: a spec, a locked decision, or a change made
  in place. One or two lines. Every session reads it before choosing a ticket.
- **Notes:** the domain, the skills each session should use, standing preferences for this effort.
- **Decisions so far:** one line per finished ticket: its title as a link, and for a decision of
  the developer a link to his answer with a quote of it. Never the gist in an agent's words.
- **Not yet specified:** what we can tell is coming but cannot yet state as a precise question.
  Written loosely. It is in scope.
- **Out of scope:** work ruled beyond the destination, one line each with the reason. It never
  comes back into this map.

Open tickets are not listed on the map: they are its child cards, read with `hylla_card_children`.

## A ticket is one child card

Title: `<kind>: <the question>`, the kind one of `research`, `prototype`, `grilling`, `task`. Its
text is the question, sized to one session. The answer is not in the text; it is the card's outcome
when it is done.

- **research** (the agent alone): find a fact a decision waits on, from documents, outside sources
  or the code. Use the research skill. Findings go on the card.
- **grilling** (with the developer): the default. Run the grilling skill; it rules how a question
  is asked and where its answer lives. The map is the grilling's parent card. A grilling ticket is
  one group of connected questions: they are board questions on the ticket's own card, and no
  other card is made for them. The agent never answers for him.
- **prototype** (with the developer): a cheap, rough thing to react to, when "how should it look or
  behave" is the question. Run the prototype skill.
- **task** (either): manual work a decision waits on, such as an account or a data move. Done when
  the work is done; the outcome records what was done and the facts later tickets need. Never a
  key or a secret.

A session **claims** a ticket before any work: its queue row reported started, the card moved to
Running. A ticket that waits on another has that blocker on its board queue row (`blocked_by` in
`hylla_assignment_set`) and a titled link to it in its text. There is no Blocked column. The
**frontier** is what the queue offers next: the map's tickets whose blockers are all done.

## Fog, and out of scope

Do not chart what cannot be seen yet. A ticket exists when its question can be stated precisely
now, even if it is blocked. What cannot be stated that sharply stays in Not yet specified; do not
cut it into ticket-sized pieces early. Resolving a ticket clears the fog ahead: write the tickets
that are now sharp and remove them from Not yet specified. Work beyond the destination is out of
scope: archive its card if one exists, and leave one line with the reason in Out of scope, not in
Decisions so far.

## The two ways to run it

Resolve one ticket at a time, each in the good part of your context, research excepted. A session
may hold several related tickets of one map and stays with them until they are closed; it compacts
or hands off between tickets when its context is no longer fresh.

**Chart the map** (from a loose idea):

1. Name the destination with the developer.
2. Go wide, not deep: bring up the open decisions and the first steps that can be taken now. If no
   fog shows and the whole thing fits one session, make no map; ask him how to go on.
3. Create the map card.
4. Create the tickets that can be stated now, each in Ready with a queue row. Then set the
   blockers between them on those rows.
5. Start the research tickets, each in its own helper with a fresh context.
6. Stop. Charting resolves nothing by hand.

**Work through the map** (from a map card):

1. Read the map, not every ticket.
2. Take the ticket named, or the first the queue offers; claim it.
3. Resolve it as its kind says, reading related tickets as needed.
4. Record the answer as the card's outcome, move the card to Done, add its line to Decisions so
   far. For a grilling ticket the outcome is links to his answers with quotes, never a
   restatement.
5. Write the tickets the answer made sharp; rule out of scope what the answer put beyond the
   destination; change or archive tickets the answer made wrong.

Other sessions may be working the same map; read a card again before writing to it. Refer to every
map and ticket by its title as a link, never by a bare key.

Adapted from "wayfinder" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
