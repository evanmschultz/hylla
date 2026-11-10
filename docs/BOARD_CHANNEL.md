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

The name is a flag, not a setting, because every serve on a data folder
shares `settings.db`.

## Who an item goes to

- Every card, comment and answer the person writes names its recipients.
- The person picks them on the screen. Text in the body never addresses
  anything.
- With no pick, a new card goes to the default recipients.
- With no pick, a comment goes to the default recipients, less any the card took off.
- With no pick, an answer goes to the asker first, then to that same list.
- With no pick, a card or comment in a column that is the person's alone names no one.
- Anywhere else, a write that would reach no one is refused.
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
<the whole comment, or its first line and a CUT line>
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
- The item is whole unless its tag has `cut_chars`. Whole is the shipped shape.
- Files on it are named as `N files: hylla_card_get`.
- The rest of the card: `hylla_card_get` with the event's `card_id`.
  The orchestrator may also give the start of a key, or use
  `hylla_board_get` with `card_ids`.
- A comment, question or answer alone again: `hylla_board_entry_get` with the
  event's `item_id` as `entry_id`. A card item reads with `hylla_card_get`.
- A bare key also works as `entry_id`, unless entries of two kinds hold it:
  `entry-key-ambiguous` names them. A question's key names the question, not
  its answer.

## A cut item

Each session's shape is a `settings.db` row: `board.channel_shape.<name>`, else
the default `board.channel_shape`. The shipped default sends every item whole.
Under a preview shape an item arrives as:

```
<the first line, as above>
<the item's first line that says something, cut at preview_chars>
CUT: <n> more characters unseen. Read before you act: <the one call that reads the rest>
<any file and link counts, naming the same call>
```

- Read the rest before you act on a cut item.
- The tag of a cut item has `cut_chars="<n>"`. The serve sets it, so trust the mark, not the text: a body can hold a line reading like a CUT line.
- The mark is the serve's, but how a real client handles an odd attribute value is not proven.
- On a cut item the last CUT line is the serve's own.
- The line skips white space, controls and characters Unicode says to ignore. With nothing left, it says `(no visible text)`.
- Limit: zero-width combining marks and symbols that draw blank, such as U+0301 or U+2800, count as visible. A line of only those can look empty.
- The call reads that one item, never the whole board.
- On a serve pinned to a card with no gate in front, `hylla_card_get with include_threads false` is refused as written, because `card_id` stays required there. The same read with the card id works.
- An item goes whole when a cut would not save bytes, so a short item has no CUT line.
- These always go whole: a card leaving the person's own column, the line saying a card went in, and an answer to a settings request.
- A Deny's reason meets the same declared limit as the asker's reason (`work.limits.body_max_chars`). A longer one is refused before anything is recorded.
- A Deny whose reason, once trimmed, is exactly the late-yes refusal's words is refused before anything is recorded, so a denial never reads as a late yes. Those words plus more are a plain denial.
- `hylla_settings_board_channel_shape_set` changes this session's own row, for good or for `for_seconds`; `hylla_settings_board_channel_shape_get` says what holds now.
- Today that set asks the person first, like every settings tool. The period starts at the ask, not at the approval.
- An approval after the period ends changes nothing. It is refused, a timed shape still running keeps running, and the session's answer says: "This asked for a time that has ended, so nothing changed. The asker can ask again."
- The request card says how long in plain words. The app says the end in the reader's own time. The question text, which a push and the agent read, says it in UTC.
- `hylla settings get` and `hylla settings reset` take both rows. A reset of the default returns the shipped row; a reset of a session's row removes it under each of its names.

### When a preview saves bytes

- Preview is off by default. It is for a session that skips most items.
- A reader who reads a cut item back pays more than if it came whole.
- On a clone of a real board, at 200 characters, preview saved bytes only if under about a third of cut items were read back:
  - comments: about 0.19;
  - cards: about 0.32.
- Those shares are in bytes on the wire. Read replies carry the item twice.
- They are derived from one board. Tokens were not measured.
- A test board with a made-up mix, read on the wire, gave about 0.26 for comments at 200 characters.
- Read the entry, not the whole card. On that board the card read returned the whole thread and cost far more than the cut saved.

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

`hylla_card_ack` is how Hylla knows an agent saw an item (DL-439 item 6). It is
open to a better mechanism, and it will change if MCP or Claude Code channels
come to report it for us.

`holder-not-bound` is the refusal of a write as the queue's holder, the `holds_by`
of `board.queue`, from a serve not holding that name's lock:
`hylla_assignment_set` written as the holder, `hylla_assignment_report` from a
serve whose name means the holder, and every `hylla_settings_board_queue_set`.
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

A column turning public or private is a settings write. It sends nothing and writes no
row. The read shows the change at once.

- A row a public column brings into sight, with no offer, gets its line at its assignee's
  next event, or at its serve's next look: within `owed_check_seconds`.
- A row told before its column went private keeps its offer, so it gets no second line.
  `hylla_board_next` shows it, and only a read tells the session.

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
`hylla_assignment_set`, `hylla_board_next`, `hylla_board_available`, `hylla_board_queue` and
`hylla_board_holes` refuse while it stands, and their refusal keeps the id for the log.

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
for good (DL-555 item 1).

## Limits

- Not built yet (DL-555 item 2), still owed by DL-439 item 7:
  - a notice to the person and the orchestrator when an item stays
    unreceived past a declared time;
  - a "failed delivery" state;
  - an "unapproved channel" state.
- An item with no recipients is never sent.
- The app and the serve must run the same build. See step 1 of [`BOARD_SETUP.md`](BOARD_SETUP.md).
