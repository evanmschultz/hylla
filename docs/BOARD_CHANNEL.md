# Board channel — answers reach the session that asked

When the developer answers a board question, `hylla serve` tells the Claude Code
session that asked. The session does not poll.

Off by default. Research preview in Claude Code.

## Turn it on

In `hylla.toml`:

```toml
[board.channel]
enabled = true
poll_interval_ms = 2000     # how often work.db is checked; required
author = "orchestrator"     # whose questions to watch; see below
```

Or by env: `HYLLA_BOARD__CHANNEL__ENABLED=true`,
`HYLLA_BOARD__CHANNEL__POLL_INTERVAL_MS=2000`,
`HYLLA_BOARD__CHANNEL__AUTHOR=orchestrator`.

- **Unpinned serve** (the orchestrator): `author` is required.
- **Pinned serve** (`--card-id` + `--agent-id`): watches its own card and
  agent. Leave `author` out, or set it to the same agent.
- A setting given while `enabled` is not `true` is refused.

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
<first line of the answer>
</channel>
```

- `kind="follow_up"` when the developer asks a follow-up instead
  (`follow_up_id` replaces `answer_id`).
- Full thread: `hylla_board_get` (pinned serve: `hylla_card_get`).

## Limits

- Only answers written **after** the serve started are sent. Nothing is
  replayed after a restart; read the board for older ones.
- Behind `lagom serve`, an event written in the first moment of startup —
  while lagom runs its own `initialize` probe — can be lost.
