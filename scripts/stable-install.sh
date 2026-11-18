#!/bin/bash
# Installs a new stable Hylla on this Mac: asks the running app to quit for the update, backs up
# its data, swaps in the new app and command-line program, and reopens Hylla in the background.
#
#   scripts/stable-install.sh [--dry-run] <new Hylla.app> <new hylla program> <log file>
#
# `--dry-run` prints what would be sent and done. It connects to nothing, reads no token, writes
# no log and changes nothing.
#
# SAFETY RULES THIS SCRIPT KEEPS:
#   - It never signals any process. The app quits because it is asked to, on its own update
#     socket (`app/src-tauri/src/update_now.rs`), or because the person quits it; the session
#     daemon is never touched. An unknown process state reads as "still running".
#   - The app's token goes into the one request and nowhere else: never into the log, the
#     output or another program's arguments.
#   - Nothing is swapped before every database is backed up and passes an integrity check.
#   - On any failure before the swap it changes nothing and reopens the old app.
#   - The backup never copies a per-launch secret or a dead handle: the control token and the
#     sockets are left out. It does copy `remote-link.json` (the key the paired phones use),
#     because a restore without it would unpair every phone; the backup folder is readable by
#     the person alone.
#   - The old app and program are kept beside the backup, so the swap can be undone by hand.
#
# KNOWN LIMITS: other `hylla` programs (the session daemon, `hylla serve`) keep running the old
# code through the swap. A write they make after a database's copy is not in the backup. A
# `storage.db_path` setting that moves a database out of the data folder is not followed.
set -uo pipefail

DRY=0
if test "${1:-}" = "--dry-run"; then
  DRY=1
  shift
fi
if test "$#" -ne 3; then
  echo "usage: $0 [--dry-run] <new Hylla.app> <new hylla program> <log file>" >&2
  exit 64
fi
NEW_APP="$1"
NEW_CLI="$2"
LOG="$3"

APP=/Applications/Hylla.app
APP_BIN="$APP/Contents/MacOS/Hylla"
CLI="$HOME/.cargo/bin/hylla"
DATA="$HOME/Library/Application Support/io.hylla.app"
BACKUPS="$HOME/HyllaBackups"
# How long to wait for the quit before giving up with nothing changed.
WAIT_LIMIT_S=14400

# The app's update socket and this launch's token (`SOCKET_FILE`, `TOKEN_FILE` in update_now.rs).
SOCK="$DATA/app-control.sock"
TOKEN_FILE="$DATA/app-control.token"
# Who asks, as the app shows it in "Updating Hylla…" and records it.
REQUESTER="orch install"
# How long the app may wait for its page to keep its saves and show the notice: the longest it
# takes (`NOTICE_MAX_MS` in update_now.rs). The app goes on as soon as the page answers.
NOTICE_MS=10000
# The app answers within NOTICE_MS, and while it waits for the person it says so every 2 s. A
# connection silent for longer than this is given up.
ANSWER_WAIT_S=30
# How long the app may take to be gone after it said it quits.
QUIT_LIMIT_S=120
# The system's own netcat: it reads on until the app closes the connection.
NC=/usr/bin/nc

say() { printf '%s %s\n' "$(date -u +%H:%M:%SZ)" "$*" >> "$LOG"; }

# True when the app is running, and also when ps itself fails: an unknown state must never read
# as "quit". grep reads its whole input, so no early exit breaks the pipe.
app_runs() {
  local out
  out="$(ps -axo comm=)" || return 0
  test -n "$out" || return 0
  printf '%s\n' "$out" | grep -Fx -- "$APP_BIN" >/dev/null
}

# True when the process `$1` exists, and also when ps does not plainly say it is gone.
pid_runs() {
  local out rc
  out="$(ps -p "$1" -o comm= 2>/dev/null)"
  rc=$?
  if test "$rc" -eq 1 && test -z "$out"; then
    return 1
  fi
  return 0
}

# Asks the running app to quit for the update. Returns 0 with ASKED_PID set once the app says it
# quits. Returns 1 when it does not, with the reason in the log; the caller then waits for the
# person to quit. Exits 3 when the app waited for the person longer than WAIT_LIMIT_S.
ASKED_PID=""
ask_app() {
  # A traced run would print the token.
  set +x
  local token="" line said="" reason rest pid started=$SECONDS
  if ! test -S "$SOCK"; then
    say "NOT ASKED: the app has no update socket"
    return 1
  fi
  if ! test -x "$NC"; then
    say "NOT ASKED: $NC is missing"
    return 1
  fi
  # The file ends without a newline, so `read` fills the variable and still returns nonzero.
  { IFS= read -r token < "$TOKEN_FILE"; } 2>/dev/null || true
  if ! [[ "$token" =~ ^[0-9a-f]{64}$ ]]; then
    say "NOT ASKED: the app's token file is missing or holds no token"
    return 1
  fi
  say "ASKING the app to update (requester \"$REQUESTER\", notice ${NOTICE_MS} ms)"
  # `printf` is the shell's own, so the token is in no program's arguments. Closing this end is
  # how the app hears that nobody waits any more, and it then quits nothing.
  exec 3< <(printf '{"action":"update_now","token":"%s","requester":"%s","notice_ms":%s}\n' \
    "$token" "$REQUESTER" "$NOTICE_MS" | "$NC" -U -w $((ANSWER_WAIT_S * 2)) "$SOCK" 2>/dev/null)
  while :; do
    if ! IFS= read -r -t "$ANSWER_WAIT_S" -u 3 line; then
      say "NOT UPDATING: the app gave no answer"
      break
    fi
    # Nothing the app sends holds the token today; this keeps it out of the log if that changes.
    line="${line//$token/<token>}"
    case "$line" in
      '{"waiting":"'*)
        reason="${line#\{\"waiting\":\"}"
        reason="${reason%\"\}}"
        if test "$reason" != "$said"; then
          said="$reason"
          say "THE APP WAITS: $reason"
        fi
        if test $((SECONDS - started)) -ge "$WAIT_LIMIT_S"; then
          exec 3<&-
          say "GAVE UP after ${WAIT_LIMIT_S}s of the app waiting for the person; nothing done"
          exit 3
        fi
        ;;
      '{"ok":true,"pid":'*)
        rest="${line#\{\"ok\":true,\"pid\":}"
        pid="${rest%%[!0-9]*}"
        if test -z "$pid"; then
          say "NOT UPDATING: the app's answer names no pid: $line"
          break
        fi
        ASKED_PID="$pid"
        case "$line" in
          *'"notice_shown":true'*) say "THE APP QUITS for the update (pid $pid); it showed its notice" ;;
          *) say "THE APP QUITS for the update (pid $pid); no window showed the notice" ;;
        esac
        break
        ;;
      '{"ok":false'*)
        reason="${line#*\"error\":\"}"
        reason="${reason%\"\}}"
        say "THE APP DID NOT UPDATE: $reason"
        break
        ;;
      *)
        say "NOT UPDATING: the app's answer was not understood: $line"
        break
        ;;
    esac
  done
  exec 3<&-
  token=""
  test -n "$ASKED_PID"
}

# What a real run would send and do, on standard output. Nothing is opened but the process list.
dry_run() {
  local n state
  have() { if "$@"; then echo "there"; else echo "MISSING (a real run stops here, nothing done)"; fi; }
  echo "DRY RUN: nothing is sent, read from the token file, written or changed."
  echo "new app:      $NEW_APP: $(have test -d "$NEW_APP")"
  echo "new program:  $NEW_CLI: $(have test -x "$NEW_CLI")"
  echo "log file:     $LOG (not written in a dry run)"
  echo "data folder:  $DATA: $(have test -d "$DATA")"
  for n in $DBS; do
    echo "database:     $n: $(have test -f "$DATA/$n")"
  done
  if app_runs; then
    state="running (or its state is unknown)"
  else
    state="NOT running (a real run stops here, nothing done)"
  fi
  echo "the app:      $APP_BIN: $state"
  if test -S "$SOCK"; then state="there"; else state="missing (a real run waits for the person to quit)"; fi
  echo "update socket: $state"
  if test -f "$TOKEN_FILE"; then state="there (not read)"; else state="missing (a real run waits for the person to quit)"; fi
  echo "token file:   $state"
  echo "WOULD SEND, one line, through $NC -U -w $((ANSWER_WAIT_S * 2)) to the app's update socket:"
  printf '  {"action":"update_now","token":"%s","requester":"%s","notice_ms":%s}\n' \
    "<this launch's token: 64 hex characters, never printed>" "$REQUESTER" "$NOTICE_MS"
  echo "WOULD THEN, for each line the app answers (silent for ${ANSWER_WAIT_S}s: give up asking):"
  echo "  {\"waiting\":\"<reason>\"}: log the reason once and keep waiting, up to ${WAIT_LIMIT_S}s"
  echo "  {\"ok\":true,\"pid\":N,...}: wait up to ${QUIT_LIMIT_S}s for pid N to be gone; no signal is sent"
  echo "  {\"ok\":false,...,\"error\":\"<why>\"}: log why, then wait for the person to quit the app"
  echo "WOULD THEN: wait until $APP_BIN is not running (up to ${WAIT_LIMIT_S}s) and stays so for 6s;"
  echo "  back up $DBS and the rest of the data folder under $BACKUPS/stable-<stamp>;"
  echo "  keep the old app and program under $BACKUPS/prev-<stamp>;"
  echo "  copy the new app to $APP and the new program to $CLI;"
  echo "  open -g $APP"
}

# The four databases the app keeps (crates/hylla-config/src/data_dir.rs). All must be there: a
# backup of fewer is not a backup.
DBS="hylla.db settings.db audit.db work.db"

if test "$DRY" = 1; then
  dry_run
  exit 0
fi

# Every later failure is reported through the log, so a log that cannot be written stops here.
touch "$LOG" || { echo "cannot write the log file $LOG" >&2; exit 2; }
test -d "$NEW_APP" || { say "ABORT: new app missing"; exit 2; }
test -f "$NEW_CLI" && test -x "$NEW_CLI" || { say "ABORT: new program missing"; exit 2; }
test -d "$DATA" || { say "ABORT: data folder missing"; exit 2; }
for n in $DBS; do
  test -f "$DATA/$n" || { say "ABORT: database missing: $n; nothing done"; exit 2; }
done
app_runs || { say "ABORT: the app is not running at start; nothing done"; exit 2; }

waited=0
if ask_app; then
  while pid_runs "$ASKED_PID"; do
    sleep 1
    waited=$((waited + 1))
    if test "$waited" -ge "$QUIT_LIMIT_S"; then
      say "the app (pid $ASKED_PID) said it quits but is still running after ${QUIT_LIMIT_S}s"
      break
    fi
  done
else
  say "The app did not quit for the update by itself. Quit Hylla by hand and the install goes on."
fi

say "WAITING for the app to quit"
while app_runs; do
  sleep 2
  waited=$((waited + 2))
  if test "$waited" -ge "$WAIT_LIMIT_S"; then
    say "GAVE UP after ${WAIT_LIMIT_S}s; nothing done"
    exit 3
  fi
done
# The quit must hold: an app seen again within a few seconds was a restart, not a quit.
for _ in 1 2 3; do
  sleep 2
  if app_runs; then
    say "ABORT: the app was seen again after the quit; nothing done"
    exit 3
  fi
done
say "APP QUIT seen after ${waited}s"

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
B="$BACKUPS/stable-$STAMP"
PREV="$BACKUPS/prev-$STAMP"
mkdir -p "$B" && chmod 700 "$B" || { say "ABORT: cannot make backup folder"; open -g "$APP"; exit 4; }
ok=1
for n in $DBS; do
  f="$DATA/$n"
  # One read transaction gives one consistent copy, however much another program writes
  # meanwhile; the step-by-step `.backup` starts again on every such write. Read-only, so the
  # live file and its write-ahead log are left exactly as they are.
  if sqlite3 -readonly "$f" "VACUUM INTO '$B/$n'" && test "$(sqlite3 -readonly "$B/$n" 'PRAGMA integrity_check;')" = ok; then
    say "backup ok: $n ($(stat -f %z "$B/$n") bytes)"
  else
    say "BACKUP FAILED: $n"
    ok=0
    break
  fi
done
if test "$ok" = 1; then
  rsync -a --no-specials \
    --exclude '*.db' --exclude '*.db-wal' --exclude '*.db-shm' \
    --exclude '*.token' --exclude '*.sock' --exclude '*.socket' \
    "$DATA/" "$B/" || { say "BACKUP FAILED: rsync"; ok=0; }
fi
if test "$ok" != 1; then
  say "ABORT before swap: old app reopened, nothing changed"
  open -g "$APP"
  exit 4
fi
say "BACKUP DONE: $B"

# The backup takes minutes. An app opened again meanwhile must not have its bundle moved.
if app_runs; then
  say "ABORT: the app was opened again during the backup; nothing swapped (backup kept)"
  exit 3
fi
mkdir -p "$PREV" || { say "ABORT: cannot make prev folder"; open -g "$APP"; exit 5; }
# Putting the old app back is a rename only on one volume; across volumes it is a copy that
# can fail when the disk is full.
if test "$(stat -f %d "$PREV")" != "$(stat -f %d /Applications)"; then
  say "ABORT: the backup folder is on another volume than /Applications; nothing swapped"
  open -g "$APP"
  exit 5
fi
cp -p "$CLI" "$PREV/hylla" || { say "ABORT: cannot keep old program"; open -g "$APP"; exit 5; }
mv "$APP" "$PREV/Hylla.app" || { say "ABORT: cannot move old app"; open -g "$APP"; exit 5; }
if ! ditto "$NEW_APP" "$APP"; then
  say "SWAP FAILED copying the new app; putting the old one back"
  rm -rf "$APP"
  mv "$PREV/Hylla.app" "$APP" || say "RESTORE FAILED: the old app is in $PREV/Hylla.app; move it back by hand"
  open -g "$APP"
  exit 6
fi
if cp -p "$NEW_CLI" "$CLI.new" && mv -f "$CLI.new" "$CLI"; then
  say "program swapped"
else
  say "PROGRAM SWAP FAILED: the old program stays; the app is new"
fi
open -g "$APP"
sleep 5
if app_runs; then
  say "SWAP PASS: new app running; old kept in $PREV"
else
  say "SWAP DONE but the app is not seen running; open it by hand"
fi
