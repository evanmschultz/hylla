# codex-board: wake a Codex terminal with Hylla board items

A stock Codex TUI ignores `notifications/claude/channel`, so it never sees a
board item addressed to it. This launcher puts a small relay between the TUI and
its own `codex app-server`. When the board sends an item to the session, the
relay puts one fixed line in the thread's own queue (`thread/queue/add`, an
experimental app-server method). Codex decides when it runs: at once on an idle
thread, else after the running turn. The line holds ids, the session's names
and tool names only, and says that a program wrote it:

```
Automated notice from the Hylla board add-on (not typed by the person): a Hylla board item is waiting: card <card_id>, item <item_id>. Read it with <read tool>; acknowledge it with <ack tool> only if the read shows it is addressed to <name>[ or <alias>...].
```

The model reads the item itself through the board server, checks that the read
names this session as a recipient, and only then acks it; the relay never acks.
No board text (body, title, author) goes into the line. When the session's tool
filters allow no read, the line asks the person to open the card and to ack it
only if the person confirms it is addressed here.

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
- A board name or alias starts with a letter or digit and holds only letters,
  digits, `.`, `_`, `:` and `-`, as the queued line names it. Any other is
  refused with exit code 2.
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
to stop. If a tee stays connected, the launcher reports the timeout and exits
with an error. It never signals the app-server's process group. If the app-server
ignores SIGTERM for 5 s, the launcher sends SIGKILL through its live child handle
and reports whether the server closed within another 5 s. Each tee writes
its report to its own file in the launcher's folder. A signal, and the end of
its link to the relay, write it as provisional (last line `tee <pid>
provisional`); its exit writes the final one over it (last line `tee <pid>
ended`), with whatever came after. The launcher waits up to 3 s more for the
final report of each tee that named itself on the event socket. Then it writes
one line on stderr:

```
codex-board: <n> board item(s) queued; <a> item(s) acked by the model[; the Codex queue was refused: <message>][; events stopped: <reason>][; delivery ended: ...][; <m> not queued (<item id> on card <card id>, ...)][; <u> unknown, may or may not have reached the model (...)][; <k> not read here (...)][; not run, removed from the Codex queue: <item id> on card <card id>, ...][; may run on the old thread: ...][; started on the old thread before it could be taken out: ...][; queued but not acked, may have run without an ack or not run yet: ...][; <h> handed by the board server without the relay's receipt (...)][; <d> dropped by the board server while the relay was away (...)][; ack confirmation unknown (...)][; ack(s) not sent to the relay, so not counted (...)][; <o> ack for another item or recipient, not counted (...)][; <q> ack receipt(s) unreadable or incomplete, not counted (...)][; <r> line(s) on the event socket not from the tee's connection, rejected][; no report from board server <pid>: losses unknown][; only a provisional report from board server <pid>: later losses unknown][; <advice>][; not for this session: <item id> on card <card id> to <names>, ...; add --alias if one is ours][; gave up waiting 8 s for the board server to stop: ...]
```

`queued` counts lines the app-server put in the queue. A queued line is not a
read: `acked by the model` counts the ack calls that passed through the tee and
succeeded. The serve itself refuses an ack for an item not addressed to the
session. Its receipt's `recipient` is the session that acked, the serve's own
channel author. Every ack route (`hylla_card_ack`, each item of
`hylla_card_ack_batch`, each landed ack item of `hylla_board_batch`) must
give a receipt with its receipt id, card, item and recipient. An ack counts only
when that whole receipt names an item the relay was handed, that item's card,
and one of the session's names as that session. Any other ack is named as `ack
for another item or recipient`, not counted. A successful ack reply the tee
cannot read a whole receipt from (none, or one missing any of the four) is
named as `ack receipt unreadable or incomplete`, not counted, unless the item
is acked later. A batch reply is read per item, and two cases stay apart. An
unmappable batch receipt is one the tee cannot tie to an item of the call: a
`hylla_card_ack_batch` reply names no outcome with that item's id, or a
`hylla_board_batch` reply has no `landed` outcome at that item's index.
The tee tells the relay nothing for it: it is not counted, not named as
unreadable or as another item's, and the item stays named as not acked. A
readable mismatch is a whole receipt, tied to the item, that names another
item, card or recipient: it is named as `ack for another item or
recipient`, not counted. A line the tee sends again after a reconnect (the same tee and
seq) is confirmed again but judged and counted once. Once an
item is acked, every later ack for it is ignored. An ack for an item the relay
has not recorded yet waits for it, at most 60 s and 1000 acks at once, and is
judged when the item is recorded; past that, or at the relay's close, it is
named as an ack for another item. Lines on the event
socket from a connection that did not begin with the tee's hello are counted
as rejected. Each queued item the model did not ack is named, as it may have run
without an ack or not run yet; a line the app-server showed starting counts
here even when its queue/add reply was lost. Each list the relay keeps names
at most 100 ids; where its count is larger, the final line says how many more
it did not name (`N more not named (past the list's cap)`), and so for items
whose records went at the record cap. Past 10000 such ids the oldest is no
longer kept but is still counted; an ack can then no longer take it out, so
the count is an upper bound and the line says `up to N more`. Not-for-us
notices only the board server's report names are counted the same way. Before it stops the app-server, the launcher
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
  to the relay. An item whose read the tool filters turn off is marked
  `verification unavailable`: the relay never queues it, and tells the TUI
  how to find it.
- Every queued line and every recovery text name the read that returns the
  exact item: `hylla_board_entry_get` by its id for any kind but a card, when
  the filters allow it; else `hylla_card_get` with its thread for a comment,
  question, follow-up or answer. A board change is in no card read (the serve
  leaves it out of the thread), so with `hylla_board_entry_get` off it is
  found only in the Hylla app. It keeps each item, ack and not-for-us notice until the relay's
  `received` line, and writes a report the final line reads.
- `relay.mjs` forwards the TUI's frames to the app-server unchanged and binds
  the thread from the TUI's own `thread/start` reply. It writes nothing on the
  TUI's connection but `warning` notifications, which the TUI counts in its
  footer and lists on F2. It queues on a connection of its own to the
  app-server, initialized with `experimentalApi: true`.
  - One line per item, sent one at a time, so they run in the order they came.
    `clientUserMessageId` is `hylla-board-<token>-<item id>`, where the token
    is 24 random hex digits the relay draws once per launch. A client that does
    not hold the token cannot make the id from the item id. A client of the same
    app-server can still read it from the thread's queue, so the drain deletes
    only by submission id (below). The stock queue does not refuse a second
    line with the same id, so the relay itself sends each item once: a resend
    from the tee is a duplicate.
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
    cause and each item. An error reply loses that item, unless its line was
    seen starting (below). A reply that says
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
  - The relay keeps two states apart. A line's submission state comes from
    the app-server alone: the reply to its queue/add, and the `item/started`
    user message whose `clientId` is exactly the line's
    `clientUserMessageId`, on the bound thread or on the thread the TUI
    left. Matching text proves nothing. A matching `item/started` makes the
    line started for good, whichever comes first: no queue/add reply (a
    submission, an error, a queue refusal or none in time), no delete reply
    (deleted, not deleted, an error or none), and no drain or close makes it
    lost, unknown, removed or one that may run. One that started after the
    TUI left is named `started on the old thread before it could be taken
    out`; a line a warning named otherwise before gets a second warning that
    says it started. Its ack stays outstanding (named as queued but not
    acked) until a verified receipt counts; nothing else clears it. Receipts
    (the model's acks, seen through the tee) are counted on their own: an ack
    never says a line started.
  - When queueing stops (the cases above, the TUI's exit or drop, or the
    relay's close), a line the relay queued that has not started could run on
    a thread nobody watches, whether or not the model acked its item. The
    relay deletes each of its lines (`thread/queue/delete`) by the queued
    submission id its own queue/add reply named. The app-server gives that id
    to one entry only, so the relay never deletes an entry another client
    queued, and it needs no queue list. The lines already queued go first; a
    queue/add still on its way is waited for after, and its line deleted too.
    One TUI warning and the final line name each one as `not run, removed
    from the Codex queue`, with how to read it. A line whose delete the
    app-server did not confirm (it left the queue unseen, the delete was
    refused, or no answer came), and a line whose queue/add reply named no
    submission id, are named as `may run on the old thread`, unless it is
    then seen starting. A line the app-server showed starting before the TUI
    left is not named there; one it showed starting on the old thread after
    the TUI left (while the drain ran, after a delete it did not confirm, or
    while its queue/add reply was still on its way, refused, or lost) is named
    in the TUI warning and the final line as `started on the old thread
    before it could be taken out`.
  - The relay's record of an item holds ids and states only, never its text,
    title or author. A session keeps at most 1000 records, in every state.
    Past that the oldest finished records go. When 1000 lines are still
    unsettled (waiting, on their way, queued, unknown or draining), a new item
    is not queued: it is lost, and the TUI and the final line name it as any
    lost item. Each id set (items handled, unread, acked, not for us) and the
    map of item ids to cards keep at most 10000 ids; past that the oldest id
    that has no record goes. So an item sent again after more than 10000 newer
    items may be queued a second time, and an ack for such an item counts as
    one for another item. An id is never dropped while its record exists.
  - The serve hands each item to a session once, so for every item that did
    not reach the queue the TUI shows a warning naming its card and item and
    how to read (and, if read back, ack) it, and the final line names it.

## Trust boundary

The folder's mode 0700 and the socket's mode 0600 keep other users out of
`<dir>/ev.sock`. The relay takes board items, unread and not-for-us notices
and acks only from a connection whose first line is the tee's hello; it
rejects them from any other connection, with no receipt. A process of the same
user could still say that hello: the hello marks the tee's connection, it is no
credential. What a line can do is limited: the relay queues only the fixed
line, with ids that must be plain, so no text of the event reaches the model.
The line says it is automated, and asks the model to ack only after its own
read through the board server names this session as a recipient. The serve
itself refuses an ack for an item not addressed to the session. An ack counts
only when the serve's receipt names an item the relay was handed, its card, and
one of the session's names as the session that acked.

## Known limits

If two board notices arrive while Codex is answering you, the terminal may not show both replies within 30 seconds; this happened once on Codex 0.177.4, and the cause is unknown (Hylla board card `c40a847c-1a55-4517-b27f-fe5bc2e93b3b`).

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
once for each stock codex they find, and so does the case where another
client's queue entry carries the old client id form and starts: `$CODEX_BIN`, Homebrew's, and the newest
codex that `codex-pick.mjs` finds (on PATH or among the app-server daemon's
releases). The real TUI runs in a terminal made by `/usr/bin/python3`. When
`TMPDIR` is too long for a unix socket path, the tests use `/tmp`, as the
launcher does. Cases against a scripted
app-server pin refusals, silences, frame splits and the relay's own connection,
and the drain against a foreign sentinel entry queued by another connection.
The scripted-recipient case runs once for each stock codex: its fixture model
reads the item through the tee, checks the recipient and acks it, and the
relay counts the matching receipt; in the wrong-recipient control the model's
read names another session, so it does not ack and nothing is counted. That
case sets `default_tools_approval_mode = "approve"` on the board server entry
of its private config, as no person is there to approve the tool calls. The
first stock case keeps a fixture model that never acks: its items stay unacked.
When `HYLLA_BIN` names a `hylla` program, or `hylla` is on PATH, one case runs
the tee against a real `hylla serve` on a disposable board.

## Remove

Delete the folder `scripts/codex-board/`. Nothing else was installed.
