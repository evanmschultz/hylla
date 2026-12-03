# Board channel — board items reach the sessions they name

When a card, comment, question or answer names a session as a recipient, `hylla serve` hands it to that Claude Code session.
The serve checks `work.db` at the interval you save.
The session does not poll.

Off by default. Research preview in Claude Code.
These commands are for contributors who run agents on the board. Installing Hylla does not require the CLI.

## Turn it on

Two parts:

1. How often to check `work.db`, saved once:

   ```sh
   hylla settings set board.channel '{"poll_interval_ms":2000}'
   ```

2. Who this session is, per serve:

   ```sh
   hylla serve --board-channel orchestrator
   ```

- No flag: no channel. The saved row alone does nothing.
- The flag with no saved row is refused, naming the command above.
- **Pinned serve** (`--card-id` + `--agent-id`): the flag must name the same
  agent. It then gets only that card's items.
- The name holds only lowercase ASCII letters, digits, `-`, `_` and `.`.
- One live session holds a name. A second serve on a connected name is refused. A pinned serve takes no hold.
- Without a pin, an older name means the session's current name. The serve says so when it starts.
- `hylla board name remove <name> --yes`, or the orch tool `hylla_board_name_remove`, takes a name off the board. It is refused while a living session or an agent Hylla started holds the name. It is also refused for a name not on the board, an older name, a name older names still stand for, and the person's name. After it, the name is offered to no picker, and a new message to it is refused: as an unknown name, or, on a card the session wrote on or while the name is a declared default recipient, as a session not running now. When Hylla cannot read who runs, the message is stored and the writer is told. What the session wrote keeps its text.

The name is a flag, not a setting, because every serve on a data folder
shares `settings.db`.

## Who is running now

`hylla board agents` (add `--json` for every field), or the tool `hylla_board_agents`, lists the agents running now, sorted by name. Every session whose limit keeps the tool reads who is alive: the shipped board-agent, builder, planner, researcher and orchestrator limits keep it.

- An agent is listed while a running program holds its name's lock, under any name it goes by.
- The tool gives every caller the name, the agent record that holds it when one does (short id, type, state), and the queue row it is on now (card key and title, duty).
- A serve cannot read its caller's limit: the gate in front of it holds the limit and passes nothing on. So the tool gives no caller a field that a limit keeps for one tool:
  - Never the terminal. That is `hylla_terminal_list`'s.
  - Never a row's assignment id, state or rank. Those are `hylla_board_queue`'s. The queue's holders read rows there.
  - The same holds for every entry, the caller's own too. An agent reads its own row whole in `hylla_board_next`.
  - `withheld` names those four fields. They are null in every entry, and a null `work` still means no row.
- The command reads as the person and gives every field; its `withheld` is empty.
- A row on a card the reader may not see is not named. The command reads as the person, the tool as an agent.
- Not listed: an agent that ran and runs no more, a name that never ran here, and an agent record alone, whatever its state. No one is shown as gone.
- An agent pinned to a card takes no lock, so it is not listed. Every answer says so in one line. It is reached on its card.
- When a lock cannot be read, the answer says the list may miss some.
- A pinned serve is refused the tool.
- The list reads. It writes nothing and takes no lock. It is read only when asked, never by the board's own poll.

## Who an item goes to

- Every card, comment and answer the person writes names its recipients.
- The person picks them on the screen. Text in the body never addresses
  anything.
- The board's list of names offered holds only a name a send accepts. A
  session is in it while its lock is held under any of its names, or while its
  lock cannot be read. A session that ran and is not running now is not in it,
  nor one with no lock file, which never ran here. The person is always in it.
  A default recipient is in it unless it ran and is not running now. The
  desktop's and the phone's pickers offer only the names this list holds, and
  a To row that starts from the defaults starts with only those it holds. A
  card's own recipients, a Respond, a Respond all and a pick the person kept
  start as they are; a send to a name among them that ran and is not running
  now is refused. The desktop and the phone
  read the list again on every poll of the board, so a name comes off when its
  agent ends and comes back when a new agent takes it. A session last seen
  before the `board.sessions` window that no agent record holds is not looked
  at, so it is not offered.
- With no pick, a new card goes to the default recipients.
- With no pick, a comment goes to the default recipients, less any the card took off.
- With no pick, an answer goes to the asker first, then to that same list.
- With no pick, a card or comment in a column that is the person's alone names no one.
- The desktop and the phone send a new card as one with no pick while the person has not
  changed its To row, unless its column is the person's alone. They send a comment the same
  way where its To row started from the defaults (on a run's step card, or on a card that
  names no one but the person whose author is not offered), was not changed, and the card
  is in a declared column that is not the person's alone; a marked
  copy's comment is always sent as picked. A row the person changed is sent as picked, also
  when it is back to the defaults or empty.
- Anywhere else, a write that would reach no one is refused.
- A new message to a session is refused only when the session ran and is not
  running now: a lock file is there under one of its names, and no serve holds
  any of them. Every such name is named at once, and nothing is written. A held
  lock is running. The person always is.
- A name with no lock file under any of its names, in a sessions folder Hylla
  could open and verify, is sent to with no note: a pinned serve takes no hold,
  and a name may never have run. So a pinned session that has ended can still be
  sent a message. An agent's record alone decides nothing either way.
- With no pick, a default recipient that is not running is left out and the writer
  is told "skipped, not running now". A default with no lock file is sent to. When
  every default is not running, the write is refused. The stored defaults do not
  change.
- An answer to an asker who is not running is stored. It reaches the next session
  that takes the name, and the writer is told. An asker with no lock file is sent
  the answer with no note. Any other name the answer picks is checked as above.
- A change of who a card goes to checks only the names it adds.
- A sessions folder that is not there reads as no lock file: nobody holds any name, and
  the item is stored with no note.
- When the locks cannot be read (no sessions folder given, one that is there and cannot
  be opened or verified, a lock that cannot be read, a platform with no answer), nothing is refused: the
  item is stored, and the writer is told it could not be checked. A message sent in the instant an agent
  ends is stored for its name.
- A queue row may still name a session that is not running.
- See or set the default recipients:

  ```sh
  hylla settings get board.recipients
  hylla settings set board.recipients '{"default":["orchestrator"]}'
  ```

- An empty list, or a blank, padded or repeated name, is refused.
- A serve gets an item when its name, or an older name of it, is a recipient and it did not write the item itself.
- An entry sent with `notify` false is recorded and never sent.
- Nothing on a card in a column that is the person's alone goes out. The one exception is the line saying the card went in. That line names the card by its key alone.

## Launch Claude with it

```sh
claude --dangerously-load-development-channels server:<name>
```

`<name>` is the hylla MCP server's name (in [`BOARD_SETUP.md`](BOARD_SETUP.md): `hylla_board`).

Claude asks you to confirm the flag when it starts.
Run it in an interactive session. With `-p`, Claude Code ignores the flag and the channel does not register.

Without the flag, Claude Code drops every event. Nothing is lost: the item
stays unreceived and is offered to the next session (see below).

## What arrives

```
<channel source="<name>" kind="comment" card_id="…" item_id="…" to="orchestrator">
<who> commented on <card key> "<card title>":
<the whole comment>
</channel>
```

One `kind` per item:

| kind | first line |
| --- | --- |
| `card` | `<who> made card <key>: <title>`, or `<adder> added you to card <key>: <title>` |
| `comment` | `<who> commented on <key> "<title>":` |
| `board_change` | `<who> changed <key> "<title>":` (also `action`) |
| `answer` | `<who> answered: <question title>` (also `question_id`, `answer_id`) |
| `follow_up` | `<who> asked a follow-up on: <question title>` (also `question_id`, `follow_up_id`) |
| `question` | `<who> asked on <key> "<title>":` (also `question_id`) |

- `<who>` is the writer's board name. The desktop and the phone write as `developer`.
- The item arrives in full, every line of it.
- Files and links on it are named as `N files: hylla_board_entry_get` and
  `N links: hylla_board_entry_get`; on a card item, with `hylla_card_get`.
- The rest of the card: `hylla_card_get` with the event's `card_id` and
  `include_threads: true`. Without it, the read leaves the thread out.
  The orchestrator may also give the start of a key, or use
  `hylla_board_get` with `card_ids` and `include_threads: true`.
- A comment, question or answer alone again: `hylla_board_entry_get` with the
  event's `item_id` as `entry_id`. A card item reads with `hylla_card_get`.

## Say you read it: `hylla_card_ack`

```json
{"card_key": "<the event's card_id>", "item_id": "<the event's item_id>"}
```

- Call it after reading each event. It records a `received` receipt.
- The card is named `card_key`, never `card_id`: the orchestrator's lagom
  ceiling keeps no card pin, and a tool that declares `card_id` must carry one.
- A second call writes nothing and returns the first receipt.
- Refused with a code, including:
  - `card-not-found`: no such card, or a card in a column that is the person's alone;
  - `board-channel-off`: this serve was started without `--board-channel`;
  - `item-not-on-card`: the item is not on that card;
  - `not-addressed`: the item is not addressed to this serve's name;
  - `card-outside-pin`: a pinned serve, and another card.

`hylla_card_ack` is how Hylla knows an agent saw an item. It is
open to a better mechanism, and it will change if MCP or Claude Code channels
come to report it for us.

The queue's holders are the names that `holds_by` of `board.queue` matches.
`holds_by` is one name, or a list of name patterns. In a pattern, `{n}` stands for a
whole number from 1, written with no leading zero. The shipped `["orch", "orch{n}"]`
matches `orch`, `orch1` and `orch12`. It does not match `orch0`, `orch02` or
`orchestra`. A line that tells a session to ask the holder names the first entry
that is one name, here `orch`. With no such entry it names the session a pattern
matches that was seen last; with none seen it gives the patterns in words, which is
no session a message can go to. Keep one plain name in the list.

An update keeps a stored `holds_by` as it is: a store that holds the one name
`"orch"` lets only `orch` in until the row is set again. Older builds cannot
read a stored array; a one-element literal list is stored as a string. So store a
pattern or more than one entry only when every running Hylla program is the new
build. To keep the other fields of the queue,
read the row with `hylla settings get board.queue`, change only `holds_by` and set
it; `hylla settings reset board.queue` replaces the whole row with the shipped one.
One name given at a set must be a board name a serve can bind (lowercase letters,
digits, `-`, `_`, `.`); a stored name from before is read as it was written.

`holder-not-bound` is the refusal of a write as a holder from a serve that does not
speak as that name and hold its lock:
`hylla_assignment_set` written as a holder, `hylla_assignment_report` from a
serve whose name means a holder, and every `hylla_settings_board_queue_set`.
A serve started under an older name of a holder is told to start one under the
current name.
The person's yes needs no channel.

A holder and a writer that aliases make one name refuse every queue tool as
`declaration-invalid`, however the row or the alias landed, and a push says so.
`hylla settings set` on either row is the way back.

An alias touching the name the queue writes as, its `writes_as`, is refused when
it is set. One can still come to stand: stored before the queue was declared, or
by a `writes_as` declared later. A row whose assignee then means that name stays
that assignee's. No line can reach it, and it fails no other session's write.
`hylla_board_holes` shows it as `queue_name`, and `hylla_board_queue` shows that
name as the row's assignee with no flag. Fix the assignee or the alias.

## Stop lines

When a write stops work its session is running, the queue tells that session:
`Stop work on <title>: <why>. Assignment <id>. …`

- It goes under the declared `released` trigger, in the same write as the stop.
- It covers a row whose state means active and that was started or handed over:
  its card left the eligible columns, was archived or deleted, or gained a blocker.
  It also covers another writer putting such a row in a state that stops, finishes
  or waits.
- A replay sends nothing. A real new stop sends again.
- It hands over nothing. `hylla_board_next` says what comes next. A line about next
  work can land in the same write, and nothing orders the two.
- It names only what the session may see. A card now private or deleted gets no
  line: a line needs a card, and this one cannot be named. That session learns from
  its next read, or from its next report being refused.
- A row only waiting gets none: its session has not begun, and a late start is
  refused.
- A session that moves or archives its own row's card gets none for that row: it
  made the stop. The move's author is what says so, and any other route still sends
  a line.
- A session whose serve has a board channel, moving a card where it has unfinished
  duties to a releasing column such as Done, finishes those duties instead, in the
  move's own write. They are not stopped, so no stop line goes for them, and the
  work that waited on them is handed over at once. The move refuses, and nothing
  lands, when one of those duties was never started, is on hold, or still waits on
  a blocker, or when the move's author is not the serve's own name. A serve whose
  name the queue holds finishes only when it is the holder's own serve. No serve
  finishes when the board's queue cannot be read or its names do not agree.
- A duty whose card is in a releasing column does not block the work that waits
  on it, whoever moved the card there. A move by anyone else still stops that duty.
  The card moved back out blocks that work again.

A column turning public or private is a settings write. It sends nothing and writes no
row. The read shows the change at once.

- A row a public column brings into sight, with no offer, gets its line at its assignee's
  next event, or at its serve's next look: within `owed_check_seconds`.
- A row told before its column went private keeps its offer, so it gets no second line.
  `hylla_board_next` shows it, and only a read tells the session.

## Freed cards

When a release leaves a row waiting on nothing open, the same write moves that row's
card into the `moves_into` column of `board.queue`. The shipped row says `running`.
The field is optional: absent, the queue moves no card, and a release only hands the
freed row over. A row stored without it stays without it.

- It goes under the declared `released` trigger, and is written as `writes_as`.
- The row waits to start, has an assignee a line can reach, and has a rank. Its card
  is on the board, not archived, in the agent's sight, and not in a releasing or a
  settled column (`board.settled`). A card already in `moves_into` stays where it is.
- A card in a column declared `needs_human` stays there: it waits on the person, and it
  is his to move once he has answered. Its row is still freed, and its assignee is handed
  over as if no column were declared.
- The card arrives on top of the column. Its thread gets one line, "Moved from <from>
  to <to>: nothing it waits on is open.", sent to no one.
- Every agent with work on the moved card is handed what it does next, in the same
  write, by the rule every event uses. An agent busy on other work, or with better
  ranked free work, gets no line naming the card.
- A `moves_into` the board does not declare, or one whose cards are the person's alone,
  moves no card and stops no work. The release, the finish and the move land. The freed
  rows are handed over where their cards stand, as if no column were declared. A move's
  outcome (`queue_warning` of `hylla_card_move`) and a finishing write's outcome
  (`queue_warning` of `hylla_assignment_set` and `hylla_assignment_report`) warn of it,
  naming the setting and the column, when a row waiting to start was freed by it: one that
  waits on the moved card or on a duty on it, or on the row the write finished, not finished
  before. A ticket's move into `moves_into` warns when a row waiting to start stands under
  it. The desktop app's move and `hylla board card move` carry the same `queue_warning`. The settings check cannot refuse such a column: it
  does not read the board's columns.
- A move that finishes its mover's own duties moves no other card in its own write. The
  queue's write after it moves what those finishes freed.
- Only the event that released the node moves a card: a finish, an answer, a delete, a
  repair, or a move into a releasing column from one that is not. An archive, a restore, or a move
  between columns that release nothing moves no card, so a card a person moved since
  stays where he put it. The release of a card never moves that card itself.

## Cards under a card that enters `moves_into`

A card with cards under it is a ticket; the ticket is its whole tree. When a person or an
agent moves a ticket that is not archived into the `moves_into` column, the move's own
write moves every free card under it there too, at any depth. When the queue moves a freed
card there, the same holds in the queue's write.

- A card under it with work on it moves when one of its rows passes the rule for a freed
  card above. It takes the free cards under it along.
- A card under it with no work on it only groups others. It stays where it is, and the
  cards under it are judged the same way. A grouping card that is archived, or in a
  releasing or settled column such as Done or Deferred, is not looked through: everything
  under it stays. This holds on a person's or an agent's move of the ticket and on the
  queue's own move of a freed card alike. A grouping card that cannot be read is passed
  over the same way: everything under it stays, and the rest of the ticket goes on.
- Any other card stays, with everything under it: a card whose rows are held, started,
  blocked or unranked, a card in a `needs_human` column, and a card already in
  `moves_into`.
- Each moved card gets the queue's move line, sent to no one: "Moved from <from> to <to>:
  its ticket moved to <to>." Every agent with work on a
  moved card is handed what it does next under the `released` event. When a person or an
  agent moved the ticket, that event names no node: the ticket's new version is made by the
  same write. The agents with work on the ticket itself hear from the release after the
  move, which names the ticket.
- `hylla_card_move` lists the moved cards by id in `entered`, in the order they moved.
- Moving the cards under it never stops the ticket's own move. When that part fails, as
  when a card under it changed meanwhile, the ticket moves alone and `queue_warning` of
  `hylla_card_move` says why the cards under it stayed.
- A move into any other column, a restore, an archive, a create and a re-parent move no
  card under it. So does a queue with no `moves_into`, or one whose `triggers` leave out
  `released`.
- A move of the ticket costs one read of edges per level of its tree, and one read of the
  queue's rows when a card is under it.
- The queue's view of the rows holds the edge above each card it holds, at any depth, so
  the queue's own move looks through a card with no work on it too. That costs one read of
  edges per level, and none for a card whose parent the view already holds. When a card it
  moves has cards under it, it also reads the grouping cards under it that its view does
  not hold: one read of their rows per level, one more of edges when a run's card is among
  them, and none for a level without one.

## Owed work

A channel serve hands its own session the work it is owed: as its channel starts,
then every `owed_check_seconds` of `board.queue`. So a failed push or a row with no
offer does not leave a session waiting, and a session need not ask.

- It goes under the declared `owed_check` trigger, and its event names no node.
  Leave that trigger out and a serve sends nothing.
- It uses the rule every other event uses, so it sends no second line, nothing while
  a hold stands, and nothing to the queue's own name.
- A look with nothing owed reads the assignment rows and at most what those rows
  point at, no whole board, and writes nothing.
- A pinned serve, a serve with no channel and a board with no queue row do nothing.
- A failure is logged to stderr and the serve goes on.
- Only a live serve looks. A session that is gone gets its line when it next starts.

A look does not recover a lost line. The line and its offer land in one write, so
that row has an offer and a look tells it no more. Only the next session's replay
covers it, as "Delivered until received" says.

A look that hands work over makes a new version of its row. A report over the version read
before it is refused as `drift`, and `hylla_board_next` gives the new one. A row already
offered gets no look, except one passed over since, so this reaches a row that had no offer
and a row told again.

A look can land on work that just stopped. It reads the board, then writes, and its
write anchors only the row it revises, since a look must not make a new version of a
card. A card that moves away between the two, or a column that turns private, leaves
an offer and a line on work that cannot be handed over.

- `hylla_board_next` still tells the truth, and the next write touching that row
  spends the offer.
- If the card moves back first, no second line goes. `hylla_board_holes` shows the
  row as `not_started` once `quiet_seconds` have passed.
- `hylla_board_available` has the same limit.

## Duties on a deleted card

A delete ends each unfinished duty on its card in the queue's first finished state and
keeps the row; `hylla_card_delete` names them in `duties_ended`. A row it could not read
stays open, and so does every row when the step after the delete fails: that reply says so
in `queue_push_failed`. A board with no queue declared ends no duty.

## Rows on a removed column

A row on a deleted card is shown by the column the card last stood in. A column since
removed proves nothing, because it may have been private. So `hylla_board_queue` and
the `rows` of `hylla_board_holes` do not show that row, for a column that was public too.
A card deleted from a column still private goes the same way.

The queue's holder can still end such a row, and learns nothing of it:

- `hidden_rows` in `hylla_board_holes` gives the queue's holder, on a serve holding that
  name, one entry per unfinished row: `kind` (`card_gone_out_of_sight`), `close_handle`
  and `observed_at`. It has no key, duty, assignee, note or title. Any other serve gets
  an empty list and `hidden_rows_withheld: true`, so empty there never means none exist.
- `hylla_assignment_set` with `close_handle`, `author` and a state that finishes the row
  closes it. It takes no other argument, and refuses any other writer as
  `holder-not-bound`. The row keeps everything else it holds.
- The reply has only `state`, `version`, `author` and `at`.
- The handle is the row's current version, a random id. Any write of the row changes it,
  so a close over a stale handle changes nothing. Read `hylla_board_holes` again.
- A handle naming nothing, a row in sight, a finished row or a row on a card still on the
  board all get one refusal: `assignment-invalid`, with the same text. So does a stale one.
- In `hylla_assignment_set`, the card's key does not reach this row. It gets the same
  `card-not-found` as a key naming nothing, and a row id in `blocked_by` gets the same
  `assignment-invalid`. Creating a card with a deleted key is still refused, because a
  deleted key is never reused, so that write can tell the key was once used.
- A close releases what waits on the row, as any finish does: its assignee hears by the
  declared trigger. That row still counts it in `blocked_out_of_sight`, which counts each
  blocker it cannot see, finished or not.
- Its own assignee reads nothing of it either. `hylla_board_next` and
  `hylla_board_available` leave it out, `hylla_assignment_report` refuses it as a row its
  caller does not hold, and no line goes. The close above ends the duty without the key.
  A row in a state its assignee began stays with that assignee, who holds its key already:
  it can still read the row and report it finished.
- A row on a deleted card whose last column it may still see stays as it was: it shows as
  `card_gone`, and the card's key closes it.
- Only the name is compared. A later public column declared under that name shows the row
  again, and its key closes it. A later private one lists it in `hidden_rows`.

## A row that cannot be read

A row can fail to decode: a required field gone, or one written by another build. A delete
and another session's push and look go on past it, and name it. A push says so in
`queue_push_failed`, and the serve's log says so on a look. `hylla_assignment_report`,
`hylla_assignment_set`, `hylla_board_next`, `hylla_board_available`, `hylla_board_queue`,
`hylla_board_holes`, `hylla_board_agents` and `hylla board agents` refuse while it stands,
and their refusal keeps the id for the log.

The queue's holder repairs it:

- `hylla_assignment_set` with `repair_row`, the row's id as it was named, `author` and a
  state that finishes the row. It takes no other argument, and refuses any other writer
  or serve as `holder-not-bound`.
- It writes a new version of that row: finished, with only the card and duty its id names.
  Its owner, assignee, rank, blockers, offer and scope are gone, since none could be read.
- The old version stays as closed history, its bytes untouched.
- A row only a newer build can read may be blanked by a repair: its old bytes stay closed,
  and no tool restores them. This build cannot tell such a row from a broken one, so every
  repair's reply says so in `repair_warning`.
- The reply has only `state`, `version`, `author`, `at` and `repair_warning`, and
  `queue_push_failed` if what waits on the row could not all be told. That repair stands.
  If another row is bad, this names it, and the next write or look tells what was left out.
- No one who held the row is told. Nothing left says who that was.
- What waits on the row is released, as by any finish.
- An id naming a row that reads, or naming nothing, gets one refusal with one text. So does
  a row repaired already. The refusal says nothing more.
- The row is an ordinary finished one from then on. A later write can put it back to work.

## Receipts

Each item keeps one receipt per recipient and stage. Neither is ever changed.

- `delivered`: a serve wrote the item to its connection. It does not prove a session saw it.
- `received`: the session called `hylla_card_ack`.

Under each item, the board shows one line per state: "Not delivered to <name>", "Delivered to <name>" or "Received by <name>". More names show as "and N more".
One fold arrow shows every name with its times.
The item's details say "Not delivered yet", "Delivered, not yet received" or "Received".

## Delivered until received

- Nothing is marked seen when a serve starts. Items written while no session ran are still sent.
- New items go first, oldest first, starting at the first check.
- Items offered again follow, oldest first, one per check. A new message does not wait behind them.
- Within one session, each item goes once.
- An item that was delivered but never acknowledged is offered again to the
  next session. Its first line then ends `(sent again: not yet acknowledged)`.
- An acknowledged item is never offered again.
- An alias declared under two running serves makes one session of them. A line the one has
  delivered and no one has acknowledged goes to the other too, marked as sent again, until
  the serve of the older name next marks that name and ends.

Why not stop at `delivered`: Claude Code drops events from a channel it has
not approved, and Hylla cannot see that. Stopping there would lose the item
for good.

## Limits

- Not built yet, still owed:
  - a notice to the person and the orchestrator when an item stays
    unreceived past a declared time;
  - a "failed delivery" state;
  - an "unapproved channel" state.
- An item with no recipients is never sent.
- The app and the serve must run the same build. See step 1 of [`BOARD_SETUP.md`](BOARD_SETUP.md).
