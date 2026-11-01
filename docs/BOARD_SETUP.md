# Board setup — Claude asks, your phone buzzes, you answer

Claude asks a question on the board.
Your phone gets a push.
You answer on the phone or the desktop.
Claude wakes up with your answer.
Your own cards and comments reach Claude the same way.

No config file. Every setting is a `hylla settings set` command.

---

## 1. Build both from the same commit

The CLI and Hylla share one `work.db`.
An older build refuses a newer database.

**The app and `hylla serve` must run the same build.**
An older build cannot read a receipt, and it drops who an item is for when it
edits a card.

```sh
cd ~/Developer/hylla/hylla/main
cargo install --locked --path crates/hylla-cli
```

Then install and open the matching **Hylla** app.

## 2. Point the CLI at Hylla's data folder

Every command below reads and writes this folder.

```sh
export HYLLA_DATA_DIR="$HOME/Library/Application Support/io.hylla.app"
```

Use `io.hylla.app-dev` instead to set up **Hylla Dev**.

## 3. Save the embedding route

Check first. Hylla may already have one:

```sh
hylla settings get models.embed_content
```

- Fields shown → it is set. Skip this step.
- No fields → save both rows:

```sh
hylla settings set models.embed_content '{"model":"openrouter/openai/text-embedding-3-small","embedding_dim":1536,"tokenizer":"cl100k_base","max_input_tokens":8191,"max_batch_tokens":100000,"max_batch_items":96,"fallback_policy":"reject"}'
hylla settings set providers.openrouter '{"base_url":"https://openrouter.ai/api/v1","auth_mode":"api_key","key_env_var":"OPENROUTER_API_KEY","timeout_ms":60000,"connect_timeout_ms":10000}'
```

Only the variable NAME is saved. The key stays in `OPENROUTER_API_KEY`.

## 4. Save the phone push

**ntfy is being removed (DL-549); do not set it up.** Apple push (`apns`) replaces it. An
existing ntfy setup stays on beside Apple push until
Apple push is proven on your phone; then it is switched off and removed. Declare both with
`"kind":"ntfy,apns"` — see "Phone alerts for questions" in the README for the `apns` keys.

The ntfy setup, while it lasts:

Push goes to **your own ntfy server on your Mac, reached over Tailscale** — never the public
`ntfy.sh` (DL-391).

```sh
hylla settings set notify '{"enabled":true,"kind":"ntfy","url":"https://<your-mac>.<tailnet>.ts.net/<topic>","token_env_var":"NTFY_TOKEN","timeout_ms":5000,"connect_timeout_ms":3000}'
```

- `https://<your-mac>.<tailnet>.ts.net/<topic>`: your ntfy server (behind `tailscale serve`) and topic.
- `NTFY_TOKEN`: the NAME of the variable holding your ntfy access token. Export it where
  `hylla serve` runs. Drop `token_env_var` if your server needs no token.

Check the server by hand. The header goes in on stdin, so the token never sits on a command
line where `ps` shows it:

```sh
printf 'Authorization: Bearer %s' "$NTFY_TOKEN" | curl -H @- -d "hello from hylla" https://<your-mac>.<tailnet>.ts.net/<topic>
```

## 5. Save how often to check for answers

```sh
hylla settings set board.channel '{"poll_interval_ms":2000}'
```

A wrong value is refused and nothing is saved.
See everything: `hylla settings list`.

Who your writes go to when you pick no one else is already set, to
`orchestrator`. Check or change it:

```sh
hylla settings get board.recipients
hylla settings set board.recipients '{"default":["orchestrator"]}'
```

An empty list, or a blank, padded or repeated name, is refused.

## 6. Connect Claude Code to the board

Remove the old registration first. `add` fails on a name that exists.

```sh
claude mcp remove hylla_board
claude mcp add --scope local hylla_board -e HYLLA_DATA_DIR="$HOME/Library/Application Support/io.hylla.app" -- hylla serve --board-channel orchestrator
```

- `--board-channel orchestrator` wakes this session with every card, comment and answer
  addressed to `orchestrator`.
- The queue's holder must run bound like this. A write as `holds_by` from any other serve is
  refused as `holder-not-bound`.
- Claude calls `hylla_card_ack` after reading each one, so you see "Received" on the card.
- The old `--config .hylla/board.toml` form is gone.
  A file or `HYLLA_BOARD__CHANNEL__*` variable that declares `enabled` or `author` is refused.

Start the orchestrator:

```sh
claude --dangerously-load-development-channels server:hylla_board
```

- Confirm the flag once when Claude starts.
- `OPENROUTER_API_KEY` (and `NTFY_TOKEN`, deprecated, if used) must be set in that shell.
- For Apple push, the three variables `notify.apns_*_env_var` name must be set there too.
- Without the flag, answers still land on the board. Claude is just not woken.
- After a restart, anything Claude never acknowledged is sent again, marked
  `(sent again: not yet acknowledged)`.
- To catch up on the rest, tell Claude to read the board (`hylla_board_get`).
  - A short read: `include_threads: false`, or `columns`, `card_ids`, `changed_since`.
  - One card: `hylla_card_get`. Without its thread: `include_threads: false`.
  - One comment, question, answer or outcome: `hylla_board_entry_get` with its id.
  - A card's child cards, by key and title: `hylla_card_children`.
  - Put a card under another card, or take it out: `hylla_card_reparent`.

## 7. Test it (2 minutes)

1. Tell Claude: **"Ask me a test question on the board."**
   - The tool result says `notify: sent`.
2. Your phone buzzes: **Hylla has a question**.
3. Answer it on the desktop: command palette → **Open the board** → the card → type → **Answer**.
4. Claude shows a `<channel … kind="answer">` line with your answer.
5. Comment on any card, sent to `orchestrator`. Claude shows a
   `<channel … kind="comment">` line and acknowledges it.

---

## If something is wrong

| You see | Fix |
| --- | --- |
| `schema version … is newer than supported` | Step 1: rebuild the CLI. |
| `OPENROUTER_API_KEY … is unset` | Export it in the shell that starts Claude. |
| `board.channel.enabled` … `no longer read` | Remove that declaration. Use step 6. |
| `notify: failed` in the tool result | Run the `curl` check in step 4. |
| `--board-channel needs the board.channel row` | Run step 5. |
| Phone buzzes, Claude never wakes | Start Claude with the flag in step 6. |
| You answered while Claude was restarting | Nothing: it is sent when Claude's serve starts again. |
| `Pick who gets this.` | Pick at least one recipient, or set `board.recipients`. |

More detail: [`BOARD_CHANNEL.md`](BOARD_CHANNEL.md) · README "Phone alerts for questions".
