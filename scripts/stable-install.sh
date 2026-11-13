#!/bin/bash
# Installs a new stable Hylla on this Mac: waits for the person to quit the running app, backs up
# its data, swaps in the new app and command-line program, and reopens Hylla in the background.
#
#   scripts/stable-install.sh <new Hylla.app> <new hylla program> <log file>
#
# SAFETY RULES THIS SCRIPT KEEPS:
#   - It never signals any process. Only the person quits the app; the session daemon is never
#     touched. An unknown process state reads as "still running".
#   - Nothing is swapped before every database is backed up and passes an integrity check.
#   - On any failure before the swap it changes nothing and reopens the old app.
#   - The backup never copies a secret or a dead handle: the per-launch control token and the
#     sockets are left out.
#   - The old app and program are kept beside the backup, so the swap can be undone by hand.
set -uo pipefail

if test "$#" -ne 3; then
  echo "usage: $0 <new Hylla.app> <new hylla program> <log file>" >&2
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

say() { printf '%s %s\n' "$(date -u +%H:%M:%SZ)" "$*" >> "$LOG"; }

# True when the app is running, and also when ps itself fails: an unknown state must never read
# as "quit". grep reads its whole input, so no early exit breaks the pipe.
app_runs() {
  local out
  out="$(ps -axo comm=)" || return 0
  test -n "$out" || return 0
  printf '%s\n' "$out" | grep -Fx -- "$APP_BIN" >/dev/null
}

test -d "$NEW_APP" || { say "ABORT: new app missing"; exit 2; }
test -x "$NEW_CLI" || { say "ABORT: new program missing"; exit 2; }
test -d "$DATA" || { say "ABORT: data folder missing"; exit 2; }
app_runs || { say "ABORT: the app is not running at start; nothing done"; exit 2; }

say "WAITING for the app to quit"
waited=0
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
mkdir -p "$B" || { say "ABORT: cannot make backup folder"; open -g "$APP"; exit 4; }
ok=1
for f in "$DATA"/*.db; do
  n="$(basename "$f")"
  if sqlite3 "$f" ".backup '$B/$n'" && test "$(sqlite3 "$B/$n" 'PRAGMA integrity_check;')" = ok; then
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

mkdir -p "$PREV" || { say "ABORT: cannot make prev folder"; open -g "$APP"; exit 5; }
cp -p "$CLI" "$PREV/hylla" || { say "ABORT: cannot keep old program"; open -g "$APP"; exit 5; }
mv "$APP" "$PREV/Hylla.app" || { say "ABORT: cannot move old app"; open -g "$APP"; exit 5; }
if ! ditto "$NEW_APP" "$APP"; then
  say "SWAP FAILED copying the new app; putting the old one back"
  rm -rf "$APP"
  mv "$PREV/Hylla.app" "$APP"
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
