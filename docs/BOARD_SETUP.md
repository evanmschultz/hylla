# Board setup — Claude asks, your phone buzzes, you answer

Claude asks a question on the board.
Your phone gets a push.
You answer on the phone or the desktop.
Claude wakes up with your answer.
Your own cards and comments reach Claude the same way.

**This guide is for contributors who run Claude Code agents on the board. A person does these steps, except where step 1 names the orchestrator.**
No one who installs Hylla is expected to have the CLI. It is optional, and we do not recommend it.
The app's optional `hylla` command is a link to the app itself. It is not the CLI this guide builds.
Agents must not rely on the CLI. Today their board runs on it as a temporary route, until they reach the board through what the installed app ships and that is proven.

No config file. This guide saves each setting with a `hylla settings set` command.

---

## 1. Build the CLI from the installed app's commit

The CLI this guide builds and the installed app open the same data folder.

- A CLI newer than the app can move that data forward when it opens it, even for a read. The older app then refuses to start.
- A CLI older than the app is refused once a stored schema has moved. Its agent then cannot reach the board.

Matching the commit only stops these two failures.
The CLI is still a second copy of Hylla's core on the same data. It is not proven isolated or safe.

**The app and `hylla serve` must run the same build.**

Build it from the installed app's commit. Never use a later commit.

**Where an orchestrator runs the installs:** only the orchestrator does this step.
It installs the app first, then this CLI, and writes the commit on the install's board card, titled `Stable install from main <commit>`.
Other agents never run it.

**On your own machine, with no orchestrator yet:** build the app and the CLI from one commit.
Install and open the app first.

If you cannot name the commit, stop. Do not guess.

**If Hylla is already installed and has data, never put a new `hylla` over it by hand.**
A new program upgrades the settings and audit databases it opens, with no backup. It refuses a graph or board database with an obsolete schema stamp and leaves it untouched. A current stamp does not mean the file stays unchanged: opening it can add missing columns, indexes or triggers, including the vector index.
Use the install script. It asks the running app to quit for the update, and the app says "Updating Hylla…" and quits by itself. If the app does not, the script waits for you to quit it. It then backs up every database and checks each copy, swaps the app and the program together, and opens the new app:

```sh
scripts/stable-install.sh <signed Hylla.app> <signed hylla program> <log file, or ""> <release receipt> <signing team id>
```

With `""` for the log file the script writes its log to `~/Library/Logs/Hylla/stable-install/<install id>.log`, says where it is, and removes its own logs there that are older than 30 days.

GitHub builds and signs each push to main that changes the program or the app, and publishes a build as the rolling prerelease when its commit is newer than the published one (`.github/workflows/app-update.yml`); a docs, rules, tooling or phone-only push builds nothing.
It signs with an Apple Development certificate of your team and does not notarize.
It reads the signing secrets from the GitHub Environment `app-update`; limit that environment's deployment branches to main.
To install the build, run the update script from a checkout of this repository. It downloads the newest build and checks its sha256. It refuses a program that is not signed by an Apple Development or a Developer ID Application certificate Apple issued to your team, a version that is not newer than the installed app's, a commit that is not on main or is not the installed build's commit or after it, and a checkout whose `scripts/stable-install.sh` differs from the one at the build's commit (then update the checkout and run it again). Then it hands the build to the install script above:

```sh
scripts/update-from-github.sh <signing team id> [<log file, or "">]
```

With no log file, or `""`, the install script picks the place above.

**Only on a first install, where no Hylla data exists yet,** build the program in a clean checkout at that commit, from its root, and copy it onto your PATH:

```sh
cargo build --release --locked -p hylla-cli
install -m 755 target/release/hylla "$HOME/.cargo/bin/hylla"
```

Then check which `hylla` runs. Step 6 starts the first one on your PATH:

```sh
command -v hylla
```

It must print the path of the CLI you just built.
A running board server keeps its old build until it restarts.

`hylla --version` and the app's About page show no commit.
An install by `scripts/stable-install.sh` keeps its release receipt at `~/.cargo/bin/.hylla-stable-install/installed-release.json`: its `hylla_source_commit` and `mac_source_commit` name the commits of the installed program and app.
A program built and copied by hand, as above, leaves no receipt, so note its commit when you build it.

## 2. Point the CLI at Hylla's data folder

Every command below reads and writes this folder.
Finish step 1 first. A newer CLI can change this folder when it opens it.

```sh
export HYLLA_DATA_DIR="$HOME/Library/Application Support/io.hylla.app"
```

## 3. Save the embedding route

The board runs without this route. Tools that embed Hylla's corpus refuse until it is set.
Board search by meaning is off by default. When enabled, it uses the model row named by `board.search.embedding_model`.

Check first. Hylla may already have one:

```sh
hylla settings get models.embed_content
```

- Fields shown → the model is set. Also check its provider row, for example `hylla settings get providers.openrouter`. If both are set, skip this step.
- No fields → save both rows:

```sh
hylla settings set models.embed_content '{"model":"openrouter/openai/text-embedding-3-small","embedding_dim":1536,"tokenizer":"cl100k_base","max_input_tokens":8191,"max_batch_tokens":100000,"max_batch_items":96,"fallback_policy":"reject"}'
hylla settings set providers.openrouter '{"base_url":"https://openrouter.ai/api/v1","auth_mode":"api_key","key_env_var":"OPENROUTER_API_KEY","timeout_ms":60000,"connect_timeout_ms":10000}'
```

Only the variable NAME is saved. The key stays in `OPENROUTER_API_KEY`.

## 4. Save the phone push

**ntfy is being removed; do not set it up.** Apple push (`apns`) replaces it. An
existing ntfy setup stays on beside Apple push until
Apple push is proven on your phone; then it is switched off and removed. Declare both with
`"kind":"ntfy,apns"` — see "Phone alerts for questions" in the README for the `apns` keys.

```sh
hylla settings set notify '{"enabled":true,"kind":"apns","apns_topic":"io.hylla.mobile","apns_team_id_env_var":"APPLE_DEVELOPMENT_TEAM","apns_key_id_env_var":"APNS_KEY_ID","apns_key_path_env_var":"APNS_KEY_PATH","timeout_ms":5000,"connect_timeout_ms":2000}'
```

The phone must be paired and hold `phone_push_register` (Settings > Pairing > What the phone may start).

The ntfy setup, while it lasts:

Push goes to **your own ntfy server on your Mac, reached over Tailscale**.
Do not use a public ntfy server: it can read every message.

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

This runs the agent's board on the CLI. That is a temporary route, not the design.

Remove the old registration first. `add` fails on a name that exists.

```sh
claude mcp remove hylla_board
claude mcp add --scope local hylla_board -e HYLLA_DATA_DIR="$HOME/Library/Application Support/io.hylla.app" -- hylla serve --board-channel orchestrator
```

- `--board-channel orchestrator` wakes this session with each card, comment, question and answer addressed to it.
- `orchestrator` is an older name of `orch`. The session answers to both.
- These do not wake it: its own writes, and items sent with `notify: false`.
- A card in a private column, such as Drafts, sends only the one line that says it went in.
- One live session holds a name. A second serve with that name is refused.
- A holder runs bound under its current name, for example `--board-channel orch`, not an older
  name such as `orchestrator`. A holder is a name that `holds_by` matches. The
  shipped `["orch", "orch{n}"]` matches `orch`, `orch1`, `orch2` and so on: `{n}` is a whole
  number from 1 with no leading zero. A write as a holder from any other serve is refused as
  `holder-not-bound`.
- Claude calls `hylla_card_ack` after reading each one, so you see "Received" on the card.
- `--config` is refused. Every setting is a `settings.db` row.
- `HYLLA_BOARD__CHANNEL__ENABLED` or `HYLLA_BOARD__CHANNEL__AUTHOR` is refused when `hylla serve` starts.

Start the orchestrator:

```sh
claude --dangerously-load-development-channels server:hylla_board
```

- Confirm the flag once when Claude starts.
- Set the key variable your provider row names in that shell. Without it, `hylla serve` and the board still run, and a tool that embeds refuses, naming the variable.
- ntfy only: if you declared `NTFY_TOKEN`, set it there too.
- For Apple push, export the three variables `notify.apns_*_env_var` name in your shell's startup file. `hylla serve` reads a missing one from your login shell.
- Without the flag, answers still land on the board. Claude is just not woken.
- After a restart, anything Claude never acknowledged is sent again, marked
  `(sent again: not yet acknowledged)`.
- To catch up on the rest, tell Claude to read the board (`hylla_board_get`).
  - Both reads leave out comments, questions and outcomes unless asked:
    `include_threads: true`.
  - A short read: `columns`, `card_ids`, `changed_since`.
  - One card: `hylla_card_get`. With its thread: `include_threads: true`.
  - One comment, question, answer or outcome: `hylla_board_entry_get` with its id.
  - A card's child cards, by key and title: `hylla_card_children`.
  - Put a card under another card, or take it out: `hylla_card_reparent`.
  - Change one part of a card's text, or one link: `hylla_card_outline`, then `hylla_card_patch`.
  - Which columns let an edit drop a link to a card: `board.settled` (shipped: `done`, `deferred`).

## 7. Test it (2 minutes)

1. Tell Claude: **"Ask me a test question on the board."**
   - The tool result holds `notify` with `status` `sent`.
2. Your phone buzzes. Apple push says **A card needs you**. ntfy says **Hylla has a question**.
3. Answer it on the desktop: command palette → **Open the board** → the card → type → **Send reply**.
4. Claude shows a `<channel … kind="answer">` line with your answer.
5. Comment on a card outside Drafts, sent to `orchestrator`. Claude shows a
   `<channel … kind="comment">` line and acknowledges it.

---

## If something is wrong

| You see | Fix |
| --- | --- |
| The CLI says `This settings file is from a newer Hylla`, `newer than the` or `newer than supported` | The data is newer than the CLI. Run step 1 at the installed app's commit, never a later one. |
| The app will not start and says `was written by a newer Hylla build` | A newer build moved this data forward. Rebuilding the CLI does not undo this. |
| `api key environment variable … is unset or blank in …` | Export the variable it names. When the message names only this process's environment, export it where the program is started. When it names a new terminal too, export it in your shell's startup file. |
| `board.channel.enabled` … `no longer read` | Remove that declaration. Use step 6. |
| `notify` status `failed` in the tool result | Read its `error`. For ntfy, also run the `curl` check in step 4. |
| `notify` status `disabled` | The `notify` row is off. Run step 4. |
| `notify` status `off` | Phone notices for board questions are off. Turn them on under Notices in the app's Settings. |
| ``--board-channel needs the `board.channel` row`` | Run step 5. |
| Phone buzzes, Claude never wakes | Start Claude with the flag in step 6. |
| You answered while Claude was restarting | Nothing: it is sent when Claude's serve starts again. |
| `Pick who gets this` | Pick at least one recipient, or set `board.recipients`. |

More detail: [`BOARD_CHANNEL.md`](BOARD_CHANNEL.md) · README "Phone alerts for questions".
