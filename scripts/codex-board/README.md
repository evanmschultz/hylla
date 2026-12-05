# codex-board: wake a Codex terminal with Hylla board items

A stock Codex TUI ignores `notifications/claude/channel`, so it never sees a
board item addressed to it. This launcher puts a small relay between the TUI and
its own `codex app-server`. When the board sends an item to the session, the
relay puts one fixed line in the thread's own queue (`thread/queue/add`, an
experimental app-server method). Codex decides when it runs: at once on an idle
thread, else after the running turn. The line holds ids and tool names only:

```
A Hylla board item is waiting for you: card <card_id>, item <item_id>. Read it with <read tool>, then acknowledge it with <ack tool>.
```

The model reads the item itself through the board server and acks it; the
relay never acks. No board text (body, title, author) goes into the line.

It is Node built-ins only. The launcher writes no file outside its private
folder and changes no Codex or Hylla configuration file. It wraps the
`hylla_board` MCP server entry your Codex config already has. The Codex it
starts still reads `~/.codex/config.toml` (or `$CODEX_HOME`) and keeps its
normal state there. The launcher passes no key that turns off Codex's own
network fetches at start-up (its plugin sync, for one): your own Codex settings
rule there.

## Run

From the root of a checkout of this repository:

```sh
node scripts/codex-board/launch.mjs --board-name <name> -- --model <model> -- '<first prompt>'
```

- `--board-name` is the board name the serve claims. Items addressed to it wake the terminal.
  It may be left out when the serve command (your entry's, or `--serve-json`)
  names `--board-channel <name>` or `--board-channel=<name>`.
- `--alias <name>` (repeatable) is another name of the same session. The serve
  sends an item addressed to any of the session's names; the relay wakes only
  for the names it was given. The serve does not tell its client its aliases,
  so give each one here.
- Everything after `--` goes to the TUI unchanged. The codex config options
  among them (`-c`, `--config`, `--enable`, `--disable`, in either the
  two-word or the `=` form) also go to `codex mcp get` and to the app-server,
  so all three read the same config. `-p`/`--profile` is refused with exit
  code 2: `codex app-server` does not take it, so the app-server and the board
  server under it would run without the profile. Give its settings as `-c`
  options instead. An unknown option before `--` is refused.
- Each launcher option that takes a value may also be written `--option=<value>`,
  for example `--board-name=<name>` or `--alias=<name>`.
- The serve is the command of your `[mcp_servers.hylla_board]` entry. With no
  such entry, the launcher says so on stderr and runs
  `hylla serve --board-channel <name>`. `--serve-json` replaces the entry's
  command and args with a JSON array of strings, for example a minted form:
  `--serve-json '["hylla","lagom-gate","refire","--record","<mint.json>","--sha256","<hash>","--","hylla","serve","--board-channel","<name>"]'`.
  When the serve command names `--board-channel` (either spelling), the name must be
  `--board-name` or one of the `--alias` names, or the launcher refuses to start.
- `--mcp-env <KEY>` (repeatable) passes the variable `KEY` from the launcher's
  environment to the serve, added to the entry's own `env_vars`. It takes a
  name, never a value, so no value is in any process's arguments.
  `HYLLA_DATA_DIR` is passed on when it is set.
- `--codex <path>` picks the codex program (default: `$CODEX_BIN`). With
  neither, the launcher runs `--version` on `codex` on PATH and on each
  release of Codex's app-server daemon
  (`$CODEX_HOME/packages/app-server-daemon/releases/*/codex`, by default under
  `~/.codex`), and takes the newest; PATH's wins a tie. That app-server shares
  your Codex state with the daemon, so it is never older than the daemon's
  newest release. The TUI and `codex mcp get` run the same program. Before it
  starts anything, the launcher names the program, its version and the others
  it found on stderr. A `--codex` older than the daemon's newest release is
  used, with a warning line.
- `--print-entry` prints the board server entry Codex would use, as
  `codex mcp get hylla_board --json` shows it, and starts nothing.

A bad argument ends the launcher with exit code 2 and one line
`codex-board: <what is wrong>` on stderr, before anything starts.

Before it starts anything, the launcher asks Codex for your entry with
`codex mcp get hylla_board --json`. It then gives the app-server two
`-c mcp_servers.hylla_board.*` keys: `command` (this Node) and `args`
(`mcp-tee.mjs`, its own arguments, `--`, then the entry's command and args).
The tee's arguments carry the entry's `enabled_tools` and `disabled_tools`,
so the tee's own reads obey them too.
Codex merges `-c` keys into the table key by key, so every other key of the
entry stays as it is: `env`, `env_vars`, `cwd`, the timeouts, `enabled_tools`,
`disabled_tools` and approval keys. The tee runs the entry's command as its
child, so that command gets the same environment and folder. The launcher asks
`codex mcp get` again with its keys, and refuses to start if Codex merged
anything other than `command`, `args` and the `env_vars` it added. It refuses
with exit code 2 when the entry is disabled, is not a stdio server, or names no
board name and `--board-name` is not given.

The app-server runs in its own process group. A ^C in the terminal reaches
the TUI, never the app-server or the board server under it, so the board
server keeps running for as long as the TUI does.

When the TUI exits, or the launcher gets SIGTERM, SIGHUP or (before the TUI
starts) ^C, the launcher stops what it started and removes its private folder
(`$TMPDIR/cxb-*`, mode 0700). On SIGTERM or SIGHUP it passes SIGTERM to the TUI
and kills the TUI 3 s later if it still runs. After the app-server stops, it
waits up to 8 s for the board server under it (the tee and its `hylla serve`)
to stop, so the board name is free when it ends. A tee still there then gets
SIGTERM through the app-server's process group, and 2 s more. Each tee writes
its report to its own file in the launcher's folder. A signal, and the end of
its link to the relay, write it as provisional (last line `tee <pid>
provisional`); its exit writes the final one over it (last line `tee <pid>
ended`), with whatever came after. The launcher waits up to 3 s more for the
final report of each tee that named itself on the event socket. Then it writes
one line on stderr:

```
codex-board: <n> board item(s) queued; <a> item(s) acked by the model[; the Codex queue was refused: <message>][; events stopped: <reason>][; delivery ended: ...][; <m> not queued (<item id> on card <card id>, ...)][; <u> unknown, may or may not have reached the model (...)][; <k> not read here (...)][; not run, removed from the Codex queue: <item id> on card <card id>, ...][; may run on the old thread: ...][; queued but not acked, may have run without an ack or not run yet: ...][; <h> handed by the board server without the relay's receipt (...)][; <d> dropped by the board server while the relay was away (...)][; ack confirmation unknown (...)][; ack(s) not sent to the relay, so not counted (...)][; no report from board server <pid>: losses unknown][; only a provisional report from board server <pid>: later losses unknown][; <advice>][; not for this session: <item id> on card <card id> to <names>, ...; add --alias if one is ours][; gave up waiting 8 s for the board server to stop: ...]
```

`queued` counts lines the app-server put in the queue. A queued line is not a
read: `acked by the model` counts the ack calls that passed through the tee and
succeeded. Each queued item the model did not ack is named, as it may have run
without an ack or not run yet. Before it stops the app-server, the launcher
waits up to 8 s while the relay takes its lines that have not started out of
Codex's queue (see below). The advice clause says how to find each item that may not have
reached the model, names an ack only for items that were read back, and names
only tools the entry's `enabled_tools` and `disabled_tools` allow. When the
launcher exits with an error, the last 20 lines of its log follow that line,
with what the relay logged while the launcher stopped it. In that line and
those lines, control and bidi characters show as `?`, as in a TUI warning.

## What it does

- `launch.mjs` starts `codex app-server --listen unix://<dir>/as.sock`, the
  relay, and `codex --remote unix://<dir>/tui.sock` in this terminal.
- `mcp-tee.mjs` is the `hylla_board` MCP server the app-server starts. It runs
  the real serve, passes every line both ways, and reads each channel item back
  (`hylla_board_entry_get`, or `hylla_card_get` for a card) before it sends it
  to the relay. It keeps each item, ack and not-for-us notice until the relay's
  `received` line, and writes a report the final line reads.
- `relay.mjs` forwards the TUI's frames to the app-server unchanged and binds
  the thread from the TUI's own `thread/start` reply. It writes nothing on the
  TUI's connection but `warning` notifications, which the TUI counts in its
  footer and lists on F2. It queues on a connection of its own to the
  app-server, initialized with `experimentalApi: true`.
  - One line per item, sent one at a time, so they run in the order they came.
    `clientUserMessageId` is `hylla-board-item-<item id>`. The stock queue does
    not refuse a second line with the same id, so the relay itself sends each
    item once: a resend from the tee is a duplicate.
  - Only an item the tee read back, whose read confirmed its card, its id and
    that its `to` names this session, is queued. An item not read back, or
    one whose ids are not plain (letters, digits, `.`, `_`, `:`, `-`), is not
    queued; the TUI is told how to find it.
  - An item whose `to` names none of the session's names is never read or
    queued: the TUI gets one warning naming it and its names (an alias missing
    from `--alias` is the usual cause).
  - A queue/add with no reply in 15 s is unknown: it may or may not be queued,
    and is never sent again. It ends that connection; the next item goes on a
    new one, so the items keep their order. A connection that gets no reply
    to its upgrade or its `initialize` in 10 s, or whose `initialize` is
    refused, loses the items waiting for it, and one TUI warning names that
    cause and each item. An error reply loses that item. A reply that says
    the app-server has no queue for the thread (unknown method, experimental
    API needed, or an ephemeral thread) stops queueing: the TUI and the final
    line say so. Nothing else is tried.
  - The relay takes one TUI connection and refuses every later one. A
    `thread/resume`, `thread/fork`, second `thread/start` or a
    `thread/unsubscribe` of the bound thread stops queueing for the rest of
    the launch, with a TUI warning: so `/new`, `/resume` and `/fork` stop
    board items; start the launcher again. The TUI's own ephemeral side
    threads (it starts one to title the thread) are not a second start: an
    ephemeral `thread/start` whose `threadSource` is not `user`, or one that
    names no source and whose reply says the thread is ephemeral.
  - When queueing stops (the cases above, the TUI's exit or drop, or the
    relay's close), a line the relay queued that has not started could run on
    a thread nobody watches. The relay lists the old thread's queue
    (`thread/queue/list`) and deletes each of its lines still there
    (`thread/queue/delete`). The lines already queued go first; a queue/add
    still on its way is waited for after, and its line deleted too. An item
    the model acks meanwhile ran: it is not named as one that may run. One TUI warning and the final line name each one
    as `not run, removed from the Codex queue`, with how to read it. A line it
    could not delete, or whose state it does not know (it left the queue
    unseen, or no answer came), is named as `may run on the old thread`. A
    line the TUI saw start is not named there.
  - The serve hands each item to a session once, so for every item that did
    not reach the queue the TUI shows a warning naming its card and item and
    how to read (and, if read back, ack) it, and the final line names it.

## Trust boundary

Any process of the same user can connect to `<dir>/ev.sock` and send a board
event; the folder's mode 0700 and the socket's mode 0600 keep other users out.
What such a line can do is limited: the relay queues only the fixed line, with
ids that must be plain, so no text of the event reaches the model.

## Test

```sh
node --test --test-timeout=120000 scripts/codex-board/relay.test.mjs
CODEX_BIN=<another codex> node --test --test-timeout=120000 scripts/codex-board/relay.test.mjs
```

It uses a local fixture model and a fake serve, with `HOME` and `CODEX_HOME`
in a temporary folder it removes. Its Codex config sets `features.plugins =
false`, so the app-server makes no start-up plugin sync (a git clone of a
curated plugin repository into `CODEX_HOME/.tmp`, and archive and marketplace
fetches). Each stock codex it starts runs under `sandbox-exec` with no
outbound connection but to this machine, and with the proxy variables naming a
local proxy that records each connection and lets none out. The cases assert
that nothing went out, but the TUI's own fetch of its announcement tip, which
no config key turns off and the proxy refuses. The stock cases run `$CODEX_BIN` (default
`/opt/homebrew/bin/codex`). The real-TUI case and the queue-drain case run
once for each stock codex they find: `$CODEX_BIN`, Homebrew's, and the newest
codex that `codex-pick.mjs` finds (on PATH or among the app-server daemon's
releases). The real TUI runs in a terminal made by `/usr/bin/python3`. When
`TMPDIR` is too long for a unix socket path, the tests use `/tmp`, as the
launcher does. Cases against a scripted
app-server pin refusals, silences, frame splits and the relay's own connection.
When `HYLLA_BIN` names a `hylla` program, or `hylla` is on PATH, one case runs
the tee against a real `hylla serve` on a disposable board.

## Remove

Delete the folder `scripts/codex-board/`. Nothing else was installed.
