# Board channel — answers reach the session that asked

When the developer answers a board question, `hylla serve` tells the Claude Code
session that asked. The session does not poll.

Off by default. Research preview in Claude Code.

## Turn it on

Two parts:

1. How often to check `work.db`, saved once:

   ```sh
   hylla settings set board.channel '{"poll_interval_ms":2000}'
   ```

2. Whose questions to watch, per serve:

   ```sh
   hylla serve --board-channel orchestrator
   ```

- No flag: no channel. The saved row alone does nothing.
- The flag with no saved row is refused, naming the command above.
- **Pinned serve** (`--card-id` + `--agent-id`): the flag must name the same
  agent. It then watches that card.
- The author must be non-blank, with no leading or trailing spaces.

The author is a flag, not a setting, because every serve on a data folder
shares `settings.db`.

## Launch Claude with it

```sh
claude --dangerously-load-development-channels server:<name>
```

`<name>` is the hylla MCP server's name (in [`BOARD_SETUP.md`](BOARD_SETUP.md): `hylla_board`).

Without the flag, Claude Code drops every event. Nothing breaks; the board
still holds the answer.

## What arrives

```
<channel source="<name>" kind="answer" card_id="…" question_id="…" answer_id="…">
evan answered: <question title>
<the whole answer>
</channel>
```

- The reply arrives in full, every line of it.
- `kind="follow_up"` when the developer asks a follow-up instead
  (`follow_up_id` replaces `answer_id`). It carries the whole follow-up.
- The rest of the card: `hylla_card_get` with the event's `card_id`.
  The orchestrator may also give the start of a key, or use
  `hylla_board_get` with `card_ids`.

## Limits

- Only answers written **after** the serve started are sent. Nothing is
  replayed after a restart; read the board for older ones.
- Behind Hylla's built-in lagom gate, an event written in the first moment of
  startup — while the gate runs its own `initialize` probe — can be lost.
