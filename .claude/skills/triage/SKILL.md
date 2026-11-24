---
name: triage
description: Use when the developer or orch asks to sort incoming cards: new Backlog cards, cards addressed to orch, or one named card.
---

# triage

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**triage: who runs it.** Orch runs triage, when the developer asks or when cards arrive in Backlog or addressed to orch. The developer may name a card or a state in plain words: "what needs me", "look at <card>", "move <card> to Ready", "what can agents take".

**triage: categories and states.** A triaged card has one category and one state. Category is the title's first word: `BUG:` (something is broken) or `FEAT:` (new or better behaviour). State is the column:
- untriaged: Backlog, no category word, no owner.
- needs-info: its queue row is blocked, linked to the triage notes or the `Q:` card it waits on.
- ready for an agent: Ready, with a brief and an owner role.
- needs the developer: Discussions, saying why an agent cannot do it.
- will not be done: outcome plus Done, or an archived `OUT:` card.
If a card shows two categories or a column that does not fit its text, say so and ask before you do anything else.

**triage: moves.** An untriaged card goes to needs-info, Ready, Discussions or will-not-be-done. A needs-info card comes back to untriaged when the reporter answers. The developer may override any move. Flag a move that looks odd and ask first.

**triage: show what needs attention.** Search the board and list three buckets, oldest first, with counts and one line per card:
1. Untriaged: Backlog cards with no category word and no owner, and unanswered cards addressed to orch.
2. In triage: cards with triage notes and no decided state.
3. Cards whose queue row is blocked on information, where the reporter has answered since the last triage notes.
Let the decider pick. Every card is a titled link.

**triage: gather context.** Read the whole card: text, comments, links, author, history. Read earlier triage notes so you do not re-ask. Find the queue row for the card, if it has one. Use the `plan` rule "establish current premises": newest rulings, then graphify, then current bytes. Use glossary terms. Then run two checks:
- Already built: search the code for the behaviour by concept, not by the card's words. Say where you looked. If it exists, the card is "will not be done: already built".
- Rejected before: search the board, archived cards included, for an `OUT:` card on the same concept. Match by meaning: "night theme" matches `OUT: dark mode`.

**triage: recommend, then wait.** Give the category and state you recommend, your reasons, and a short summary of the code it touches, including whether it already exists. Wait for direction. If an `OUT:` card matches, say: "We ruled this out before because <reason>. Do you still agree?" He may confirm (link this card on the `OUT:` card, then close this one), reconsider (the `OUT:` card's outcome says so and is unarchived or archived as he rules; this card goes on through triage), or say they differ (go on through triage).

**triage: verify the claim.** Before any grilling, check that the claim holds. For a bug, reproduce it from the reporter's steps. Reading comes first; a run that builds or tests is a heavy run, sent the way `.hylla/MACHINE.md` says. Never touch the developer's real data or his running app. Report one result: confirmed (with the code path), failed, or not enough detail (a strong needs-info sign). A confirmed bug makes a much better brief.

**triage: grill if needed.** If the card needs shaping, use the grilling and domain-modeling skills, one round of questions at a time. Sharpen terms on the glossary cards as decisions land. A decision the developer rules is his answer on the board; nobody copies it elsewhere.

**triage: apply the outcome.**
- Ready for an agent: write the brief (appendix A), name the owner role, move the card to Ready.
- Needs the developer: same brief shape, plus why an agent cannot do it. Put the decision on a `Q:` card in Discussions, one question per decision, each complete: what it is, where it stands, what each answer does, your recommendation.
- Needs info: write triage notes (appendix B) as a comment addressed to the reporter's session, leave the card in its column, and ask orch to set its queue row to blocked with a link to that comment. If the reporter is the developer, the questions go on a `Q:` card and the blocked card links it.
- Will not be done, already built: the outcome links where it lives, then Done. Write no `OUT:` card.
- Will not be done, rejected bug: the outcome explains why, politely, then Done.
- Will not be done, rejected feature: the developer rules it. Then add this card to its `OUT:` card, or make one (appendix C), and give this card an outcome that links it, then Done. If he says "later, not never", it is a deferral: Deferred, with his ruling linked.
- Before MVP, a rare edge case is a child card of the release card with its declared skip, not a block.
- Every move happens in the same turn as the decision.

**triage: quick override.** If the developer says "move <card> to Ready", trust him. Say what you will do (column, brief, outcome), then do it. Skip grilling. If he moves a card to Ready with no brief, ask whether he wants one written.

**triage: resume.** If triage notes exist, read them, check what the reporter has answered, and give the updated picture before you go on. Never re-ask an answered question.

### Appendix A: the brief

The brief is the contract the taking session works from. The original text and thread are context. Write it so it still holds after weeks of code change: describe behaviour, types, signatures and config shapes; do not prescribe steps; no line numbers; a file named is a titled link.

```
Category: BUG or FEAT
Summary: one line.
Now: what happens today (for a bug, the broken behaviour).
Wanted: what happens after the work, with edge and error cases.
Key interfaces: each type, function or config shape, what changes and why.
Acceptance: each item testable on its own.
Proof: which tests show it, red first; only what changed.
Owner role: builder, planner, researcher or verifier.
Verifier reads first: yes or no, and why (yes for code that signals, starts or ends a process).
Out of scope: what not to touch, and nearby work that is separate.
```

Good: "Truncation breaks at the last word before 1024 characters and adds '...'; the total stays at or under 1024." Bad: "Fix the triage bug around line 150 of the handler."

### Appendix B: triage notes

```
Triage notes
Established so far:
- ...
Still needed from <reporter>:
- one specific question per line
```
Put everything grilling settled under "established" so it is not lost. Never ask "please give more information".

### Appendix C: the `OUT:` card

One card per concept, not per request, titled `OUT: <concept>` in words a reader knows at a glance. Its text says what is out, then why: the product's scope, a technical limit, or a ruled choice, with the ruling linked. A reason is lasting; "busy now" is a deferral, not a rejection. Add a short code sample if it makes the reason clear. End with "Asked for by:" and a titled link to each card. Archive it. If the developer later changes his mind, its outcome says so and links his ruling; old cards stay as history.

Adapted from "triage" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
