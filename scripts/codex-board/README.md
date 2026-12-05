# codex-board: wake a Codex terminal with Hylla board events

A stock Codex TUI ignores `notifications/claude/channel`, so it never sees a
board item addressed to it. This launcher puts a small relay between the TUI and
its own `codex app-server`. When the board sends an item to the session, the
relay starts a turn on the TUI's thread. The item goes in as tool output
(`hylla_board_event`), not as text the person typed. The model reads it and acks
it with `hylla_card_ack` itself; the relay never acks.

It is Node built-ins only. The launcher itself writes no file outside its
private folder and changes no Codex or Hylla configuration file. It wraps the
`hylla_board` MCP server entry your Codex config already has, so the session
gets the same board server, with the same settings, as a plain `codex` run. The Codex it
starts still reads `~/.codex/config.toml` (or `$CODEX_HOME`) and keeps its
normal state there, sessions and history among it, as any `codex` run does.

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
codex-board: <n> board event turn(s) started; <a> item(s) acked by the model[; events stopped: <reason>][; delivery ended: ...][; <m> not delivered (<item ids>)][; <u> unknown, may or may not have reached the model (<item ids>)][; <k> not read here (<item ids>)][; <h> handed by the board server without the relay's receipt (<item ids>)][; <d> dropped by the board server while the relay was away (<item ids>)][; <c> ack(s) by the model the relay did not confirm, not counted above (<item ids>)][; no report from board server <pid>: losses unknown][; only a provisional report from board server <pid>: later losses unknown][; read each with hylla_card_get and ack it with hylla_card_ack if it is not acked][; not for this session: <item id> to <names>, ...; add --alias if one is ours][; gave up waiting 8 s for the board server to stop: ...]
```

A turn counts as started only when the app-server's reply to its turn/start
names a turn whose status is not `failed`, and that turn's `turn/started`
then names the bound thread. A started turn does not say the model read the
item. `acked by the model` counts items whose `hylla_card_ack` or
`hylla_card_ack_batch` call, or `ack` item of a `hylla_board_batch` call,
passed through the tee and succeeded. An item of a batch counts only when the
reply names its own outcome: a `hylla_board_batch` item whose status is
`landed`, or a `hylla_card_ack_batch` item with its receipt. A batch reply
that names no outcomes counts nothing. An ack call with no reply within the
tee's read timeout (10 s) is forgotten and counts nothing.

A tee with no report, or only a provisional one, may have lost items it never
named: the final line says so, and never reads it as none lost. The advice
clause names only tools the entry's `enabled_tools` and `disabled_tools` let
the model call; with `hylla_card_get` off it says to open each card in the
Hylla app, and with every ack tool off it says this session cannot ack them.

`events stopped` appears only when delivery stopped while the TUI ran (see
below). `delivery ended` appears when the TUI lost its connection to the relay
more than 3 s before it exited. `gave up waiting` means the board server may
still run and hold the board name. When the launcher exits with an error, the
last 20 lines of its log follow that line.

## What it does

- `launch.mjs` starts `codex app-server --listen unix://<dir>/as.sock`, the relay, and
  `codex --remote unix://<dir>/tui.sock` in this terminal.
- `mcp-tee.mjs` is the `hylla_board` MCP server the app-server starts. It runs
  the real serve and passes every line both ways. It reads each channel item
  back with `hylla_board_entry_get` (or `hylla_card_get` for a card) and sends it to the relay.
  A read with no reply in 10 s is dropped with a line on stderr, so it holds up no later item.
  When the entry's `enabled_tools` or `disabled_tools` turn that read tool off,
  the tee never calls it: the event carries only the notification's own text and
  names, with `unverified` set, and the model sees that mark.
  The tee keeps each item it hands to the relay, and each ack and not-for-us
  notice, until the relay answers with a `received` line, and sends it again
  when it reconnects. It keeps up to 1000;
  one more is dropped, with a line on stderr. Each connection to the relay
  starts with a `tee_hello` line that names the tee's pid. It names the items,
  acks and notices still without a receipt, and those it dropped, on stderr and
  in its report file (`tee-report.<pid>` in the launcher's folder), which the
  final line reads. On SIGTERM, SIGINT or SIGHUP, and before it closes its link
  to the relay, it writes the report at once as provisional, since a tee
  stopped by a signal may not get to its end; at its exit it writes the final
  report over it.
  It tells the relay of each `hylla_card_ack` or `hylla_card_ack_batch` call,
  and each `ack` item of a `hylla_board_batch` call, that passes through it and
  succeeds. Its own read ids carry a random part, and
  only a reply to one of its own reads is kept from Codex. The id of a read
  that timed out is kept until its late reply comes or the serve exits, so no
  late reply reaches Codex; that memory grows by one id per timeout over the
  serve's life.
  When the serve exits, the tee exits after the serve's last output; when the
  tee's input ends, it stops a serve still running 5 s later.
- `relay.mjs` accepts one TUI connection and refuses every later one, a
  reconnect of the same TUI too, on purpose: the relay binds one thread for the
  life of the launcher, and a reconnected TUI starts or resumes a thread of its
  own. If the TUI loses its connection and goes on running, it gets no board
  events; the final line says `delivery ended`. Start the launcher again. It binds the
  thread from the TUI's own `thread/start` reply. A `thread/resume`,
  `thread/fork` or a second `thread/start` stops event delivery for the rest of the
  session, and the TUI shows a warning that says so. So typing `/new`,
  `/resume` or `/fork` in the TUI stops board events for that launch: quit and
  start the launcher again to get them back. An item whose turn/start was
  already on its way still counts: accepted if its reply says so, else unknown
  and named when the TUI or the launcher ends.
- It starts no turn while one runs: it queues the event until the thread is idle.
  The server's own `thread/status/changed` to idle on the bound thread ends every
  turn the relay still tracks there, so a lost `turn/completed` holds nothing.
  A `turn/started` after that idle still marks its turn running: only a
  `turn/completed` says a turn is over.
- It starts no turn while the TUI works on another thread: from a TUI request
  that names a thread other than the bound one until a TUI request names the
  bound thread again. The TUI shows one warning that says items wait and why.
  When the TUI names no other thread for 60 s, the relay reads the status
  (`thread/read`) of the bound thread and of the thread the TUI last named;
  only if the server says both are idle does delivery go on. The bound
  thread's idle alone never ends the wait.
  A turn/start, review/start or compact the TUI sends for another thread holds
  delivery until its reply; the turn its reply names then holds it until its
  `turn/completed`, or until that thread reads idle. A turn that runs on
  another thread (an agent's, a detached review's) holds delivery until it ends.
  If the person submits while an event's turn/start is on its way, the stock
  app-server folds the later request into the running turn, so both reach the model.
- A TUI `review/start` whose reply names its review thread holds events for as
  long as its turn runs there. One whose reply names no thread holds events
  until its turn's `turn/started` shows (2 s at most), then for as long as that
  turn runs, on whichever thread.
- A turn/start refused while a turn runs waits for the thread to be idle
  (`turn/completed`, or `thread/status/changed` to a state other than active,
  on the bound thread), however long the turn runs. It does not count as a try.
  Silence is not idle: if a busy thread sends nothing for 60 s, the relay asks
  the app-server for its status with a `thread/read` of its own, and clears it
  only when the server says `idle`, or `notLoaded` for a thread other than the
  bound one (a thread the server has not loaded runs no turn). A read counts
  only if nothing about its thread came after the read went out: no turn/start
  request or reply, and no notification. A later one makes the read a stale
  snapshot, and it clears nothing. The bound thread reading `notLoaded` holds
  delivery: the stock app-server (0.173, 0.174) refuses a turn/start on a
  thread it has not loaded (`thread not found`). A thread the server says is
  active, in `systemError` or (the bound one) `notLoaded`, or that gets no
  answer, gets no turn/start; the relay asks again after another 60 s. The
  first `systemError` of a thread, and the first `notLoaded` of the bound
  thread, also show the TUI one warning. The
  relay never writes its `thread/read` inside a TUI message that is still
  arriving in parts; it waits for the message's end.
  A turn/start refused while the thread is idle is tried again after 1 s, then
  2 s. The third counted refusal loses the item, so an item that is always
  refused never holds later items back.
- A turn/start that gets no reply in 15 s, or whose connection goes away before
  its reply, is `unknown`: it may or may not have run. The relay never sends
  it again. Its turn may still start, so the next item waits until the server
  shows the bound thread idle: a `thread/status/changed` to idle, or, after
  60 s with nothing from the thread, a `thread/read` that says idle. The TUI
  shows a warning that says to check the item with `hylla_card_get` and ack it
  if it is not acked. A reply with no turn, or a turn that failed at once, is
  unknown too.
- Every warning and loss notice that says how to read or ack an item names only
  tools the entry's tool filters let the model call. With `hylla_card_get` off
  it says to open the card in the Hylla app; with `hylla_card_ack` off it names
  `hylla_card_ack_batch`, and with both off it says this session cannot ack the
  item. An event's `after_reading` follows the same rule.
- The relay's own request ids carry a random part per launch, and it keeps from
  the TUI only a reply whose id is one it sent. A TUI request with any other id
  gets its reply. The id of each of its requests that timed out is kept until
  its late reply comes or the TUI connection ends, so no late reply reaches the
  TUI; that memory grows by one id per timeout over the connection's life.
- The serve hands each item to a session once; it does not send it again in the
  same session. So when an item addressed to this session does not reach the
  model (three counted refusals, a read of it that fails or times out, or
  delivery stopped by a resume, a fork or a second thread), the TUI shows a
  warning that names the card id and the item id and says how to read and ack
  it. The TUI shows that warning
  only as a counter in its footer, listed on F2, so while delivery still works the relay also
  starts one turn whose tool output (`board_items_not_delivered`) names the
  items and says how to read and ack them. Losses that come while such a turn
  waits share it (up to 20 items); at most 3 such turns run per session, and
  one that fails makes no other. The final line lists the ids too. An item is a
  duplicate once the server accepted a turn/start for it, once its fate is
  unknown, or once it is lost, so an item the tee sends again is lost only once.
- An item whose `to`, or whose read-back `to`, names none of the session's
  names is not for this session, and one rule holds for it: nothing of it goes
  to the model, and it is never acked here. The tee does not read it back in
  the first case. Neither the TUI nor the model is told to read or ack it, no
  turn starts for it, and it is not counted as a loss. The serve already routes items to the session by its names and
  aliases, so such an item usually means an alias missing from `--alias`: the
  TUI shows one warning that names the item and the names it is addressed to and
  says to add `--alias` if one is ours, and the final line names them the same way.

## Trust boundary

The relay takes board events from `<dir>/ev.sock` without reading them back.
The tee reads each item back from the serve before it sends it there, but any
process of the same user can connect to that socket and send a line, and the
relay gives its text to the model as tool output. An event the tee could not
read back because the tool filters forbid the read carries `unverified`: its
text is the notification's display text. Only the folder's mode 0700
and the socket's mode 0600 limit this, to processes of the same user. Another
user cannot reach it.

## Test

```sh
node --test --test-timeout=120000 scripts/codex-board/relay.test.mjs
```

It uses a local fixture model and a fake serve, with `HOME` and `CODEX_HOME` in
a temporary folder it removes. Three cases use the stock `codex app-server`;
two of them drive the real TUI in a terminal made by `/usr/bin/python3`. The
launcher's whole-chain case wraps a `[mcp_servers.hylla_board]` entry in a
temporary config, and checks that its env, cwd and args reach the fake serve
behind the tee. One case asks the stock `codex mcp get`, through
`--print-entry`, about an entry with env, cwd, timeouts, a tool filter and a
`lagom-gate`-like wrapper command, and checks that all of them stay, and that
`-c` options after `--` reach `codex mcp get`. Codex stand-ins check which
program the launcher picks, that the config options reach `codex mcp get`,
the app-server and the TUI, and that a SIGINT to the launcher's process group
leaves the app-server running. The
cases for refusals, races, frame splits, other threads, status reads, reply
timeouts and id collisions use a scripted app-server and a hand-written TUI
client. The tee's cases for tool filters, receipts, acks, a full keep, the
report on a signal and id collisions use a relay side the test drives.
Status reads that a later turn makes stale, work the TUI starts on another
thread, a bound thread that reads `notLoaded`, more than 64 late replies, batch
ack replies with no outcomes, a report written after a signal, notices sent
again after a reconnect, advice under tool filters, and a tee that leaves no
report each have a case that fails on the relay before these rules. One
launcher case runs the tee under an app-server stand-in whose link to the relay
is cut before any receipt, and checks that the final line names the item. When `HYLLA_BIN` names a `hylla` program, or `hylla` is on PATH, one case
runs the tee against a real `hylla serve --board-channel` with `HOME` and
`HYLLA_DATA_DIR` in a temporary folder, so it never reaches the real board.
It starts its two serves one after the other: two serves that start at the
same moment on one data folder can make one of them fail to open the board
name lock (a hylla fault). It
prints which `hylla` it used, and checks that no process it started, or any
process under them, is left.

## Remove

Delete the folder `scripts/codex-board/`. Nothing else was installed.
