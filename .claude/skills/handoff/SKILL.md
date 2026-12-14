---
name: handoff
description: Use before a session closes or restarts and another session, or the same name started again, must take its work over; and when a session starts or resumes and reads its hand-off. Not for a compaction.
---

# handoff

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**handoff: when.** Before a close or a restart. Never for a compaction: after a compaction a session reads its queue row and its open cards.

**handoff: put promises on cards first.** Every promise, owed step and open question that lives only in your context gets its own card before the hand-off. The hand-off links them; it does not hold them.

**handoff: one card, for one named session.** Create one card in Running titled `HANDOFF (<your name> to <receiver>): <gist>`. The receiver is a session name. It may be your own name, for the session that starts under it next. Where the board accepts the receiver in `to`, address the card to it.

**handoff: what it holds.** Short lines with links, in this order: what you hold (lanes, branches, their state); what waits on the developer; the next steps; what is easy to forget. One line says that the MVP order and the KEEP GOING order stand. A long topic goes in a sub-card.

**handoff: at start.** A session that starts or resumes reads the hand-off card for its name, checks it against git and the board, then archives it. If the board sent it none, it searches the board for `HANDOFF` and its name. A session may read every hand-off card written under or addressed to its name, archived or not, and every card assigned or reassigned to it. Orch may read any hand-off card it needs. None of this needs the developer's yes.

**handoff: no retro.** Run no retro for a hand-off: a retro runs only when the developer asks for one.
