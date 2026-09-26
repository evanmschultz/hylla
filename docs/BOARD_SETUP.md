# Board setup — Claude asks, your phone buzzes, you answer

Claude asks a question on the board.
Your phone gets a push.
You answer on the phone or the desktop.
Claude wakes up with your answer.

Takes about 10 minutes once. The test takes 2.

---

## 1. Build both from the same commit

The CLI and Hylla Dev share one `work.db`.
An older build refuses a newer database.

```sh
cd ~/Developer/hylla/hylla/main
cargo install --locked --path crates/hylla-cli
cd app && pnpm desktop:build:dev
```

Then install the new **Hylla Dev** and open it.

## 2. Turn on push on your phone

1. Install **ntfy** from the App Store.
2. Make up a long random topic name, like `hylla-q-7f3k9x2m4w8p`.
3. In ntfy, tap **+** and subscribe to that topic on `ntfy.sh`.

Check it works — your phone should buzz:

```sh
curl -d "hello from hylla" https://ntfy.sh/<your-topic>
```

> **Privacy:** anyone who knows the topic can read the question titles.
> Only titles are sent, never the details.
> The private option (your own ntfy over Tailscale) is not set up yet.

## 3. Write the board config

```sh
mkdir -p ~/Developer/hylla/hylla/main/.hylla/board
cp ~/Developer/hylla/hylla/main/docs/examples/board-serve.toml ~/Developer/hylla/hylla/main/.hylla/board.toml
```

In `.hylla/board.toml`:

- Replace every `<you>` with `evanschultz`.
- Replace `<your-long-random-topic>` with your topic.

## 4. Connect Claude Code to the board

Run once, from `main/`:

```sh
claude mcp add --scope local hylla_board -- hylla --config /Users/evanschultz/Developer/hylla/hylla/main/.hylla/board.toml serve
```

Start the orchestrator like this:

```sh
claude --dangerously-load-development-channels server:hylla_board
```

- Claude asks you to confirm the flag once when it starts. Say yes.
- `OPENROUTER_API_KEY` must be set in that shell, or the server will not start.
- Without the flag, answers still land on the board. Claude just is not woken.
- **After any restart, tell Claude to read the board** (`hylla_board_get`). Answers given while it
  was down are on the board, but they do not wake it.

## 5. Test it (2 minutes)

1. Tell Claude: **"Ask me a test question on the board."**
   - It posts a card in `backlog` with `author: "orchestrator"`.
   - The tool result says `notify: sent`.
2. Your phone buzzes: **Hylla has a question**.
3. Answer it:
   - **Desktop:** command palette → **Open the board** → the card → type → **Answer**.
   - **Phone:** open Hylla (paired with the desktop) → the board → same steps.
4. Claude shows a `<channel … kind="answer">` line with your answer.

---

## If something is wrong

| You see | Fix |
| --- | --- |
| `schema version … is newer than supported` | Step 1: rebuild the CLI. |
| `OPENROUTER_API_KEY … is unset` | Export it in the shell that starts Claude. |
| `notify: failed` in the tool result | Check the topic URL; run the `curl` test. |
| Phone buzzes, Claude never wakes | Start Claude with the flag in step 4. |
| You answered while Claude was restarting | Tell Claude to read the board. |
| Phone cannot answer | Answer on the desktop, and tell Claude. The phone link may not allow `hylla_card_answer`. |

More detail: [`BOARD_CHANNEL.md`](BOARD_CHANNEL.md) · README "Phone alerts for questions".
