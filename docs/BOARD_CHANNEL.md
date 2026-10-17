# Board channel — what the person sends reaches the session at once

When the person sends a card, a comment or an answer on the board, `hylla serve`
hands it to each Claude Code session it is addressed to. The session does not
poll.

Off by default. Research preview in Claude Code.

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
- The name must be non-blank, with no leading or trailing spaces.

The name is a flag, not a setting, because every serve on a data folder
shares `settings.db`.

## Who an item goes to

- Every card, comment and answer the person writes names its recipients.
- The person picks them on the screen. Text in the body never addresses
  anything.
- With no pick, they go to the default recipients:

  ```sh
  hylla settings get board.recipients
  hylla settings set board.recipients '{"default":["orchestrator"]}'
  ```

- An empty list, or a blank, padded or repeated name, is refused.
- A serve gets an item when its name is a recipient and it did not write the
  item itself.

## Launch Claude with it

```sh
claude --dangerously-load-development-channels server:<name>
```

`<name>` is the hylla MCP server's name (in [`BOARD_SETUP.md`](BOARD_SETUP.md): `hylla_board`).

Without the flag, Claude Code drops every event. Nothing is lost: the item
stays unreceived and is offered to the next session (see below).

## What arrives

```
<channel source="<name>" kind="comment" card_id="…" item_id="…" to="orchestrator">
evan commented on <card key> "<card title>":
<the whole comment>
</channel>
```

One `kind` per item:

| kind | first line |
| --- | --- |
| `card` | `evan made card <key>: <title>` |
| `comment` | `evan commented on <key> "<title>":` |
| `answer` | `evan answered: <question title>` (also `question_id`, `answer_id`) |
| `follow_up` | `evan asked a follow-up on: <question title>` (also `question_id`, `follow_up_id`) |
| `question` | `<who> asked on <key> "<title>":` |

- The item arrives in full, every line of it.
- Files on it are named as `N files: hylla_card_get`.
- The rest of the card: `hylla_card_get` with the event's `card_id`.
  The orchestrator may also give the start of a key, or use
  `hylla_board_get` with `card_ids`.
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
- Refused, each with its own code:
  - `board-channel-off`: this serve was started without `--board-channel`;
  - `item-not-on-card`: the item is not on that card;
  - `not-addressed`: the item is not addressed to this serve's name;
  - `card-outside-pin`: a pinned serve, and another card.

This call is how Hylla knows an agent saw an item (DL-439 item 6). It is open
to a better mechanism, and it will change if MCP or Claude Code channels come
to report it for us.

## Receipts

Each item keeps one receipt per recipient and stage. Neither is ever changed.

- `delivered`: this serve handed the item to its session.
- `received`: the session called `hylla_card_ack`.

The board shows them as "Not delivered yet", "Delivered, not yet received"
and "Received".

## Delivered until received

- Nothing is marked seen when a serve starts. Items written while no session
  ran go out on the first check, oldest first.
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
- An item written before this build has no recipients and is never sent.
- The app and the serve must run the same build: an older build cannot read
  a receipt, and drops recipients when it edits a card.
