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

## 3. Save the board settings

No file to write. Settings live in Hylla Dev's `settings.db`.

Point the CLI at Hylla Dev's folder.
The CLI is a release build, so without this it reads a different folder.

```sh
export HYLLA_DATA_DIR="$HOME/Library/Application Support/io.hylla.app-dev"
```

Check the embedding route first. Hylla Dev may already have it:

```sh
hylla settings get models.embed_content
```

If it shows no fields, save it. The key NAME is stored; the key stays in `OPENROUTER_API_KEY`.

```sh
hylla settings set models.embed_content '{"model":"openai/text-embedding-3-small","embedding_dim":1536,"tokenizer":"cl100k_base","max_input_tokens":8191,"max_batch_tokens":100000,"max_batch_items":96,"fallback_policy":"reject"}'
hylla settings set providers.openai '{"base_url":"https://openrouter.ai/api/v1","auth_mode":"api_key","key_env_var":"OPENROUTER_API_KEY","timeout_ms":60000,"connect_timeout_ms":10000}'
```

Save the phone push (use your topic) and how often to check for answers:

```sh
hylla settings set notify '{"enabled":true,"kind":"ntfy","url":"https://ntfy.sh/<your-topic>","timeout_ms":5000,"connect_timeout_ms":3000}'
hylla settings set board.channel '{"poll_interval_ms":2000}'
```

A wrong value is refused and nothing is saved.
See everything: `hylla settings list`.

## 4. Connect Claude Code to the board

Run once, from `main/`:

```sh
claude mcp add --scope local hylla_board -e HYLLA_DATA_DIR="$HOME/Library/Application Support/io.hylla.app-dev" -- hylla serve --board-channel orchestrator
```

`--board-channel orchestrator` wakes this session when an `orchestrator` question is answered.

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
| `--board-channel needs the board.channel row` | Run the last command in step 3. |
| Phone buzzes, Claude never wakes | Start Claude with the flag in step 4. |
| You answered while Claude was restarting | Tell Claude to read the board. |
| Phone cannot answer | Answer on the desktop, and tell Claude. The phone link may not allow `hylla_card_answer`. |

More detail: [`BOARD_CHANNEL.md`](BOARD_CHANNEL.md) · README "Phone alerts for questions".
