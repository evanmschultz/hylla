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

This call is how Hylla knows an agent saw an item (DL-439 item 6). It is open
to a better mechanism, and it will change if MCP or Claude Code channels come
to report it for us.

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
