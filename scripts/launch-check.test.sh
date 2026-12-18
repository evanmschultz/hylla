#!/bin/bash
# bash scripts/launch-check.test.sh [part of a test name]
# Only the stand-ins below run. Even the crash reports live under the test root.
set -uo pipefail
HERE="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 2
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/launch-check-test.XXXXXX")" || exit 2
trap 'rm -rf -- "$ROOT"' EXIT

fail() { echo "  $*"; exit 1; }

setup() {
  local dir
  dir="$(mktemp -d "$ROOT/case.XXXXXX")" || exit 99
  export HOME="$dir" TMPDIR="$dir/tmp" GITHUB_ACTIONS=true LAUNCH_CHECK_SECONDS=1
  export HYLLA_DATA_DIR="$dir/existing" HYLLA_STORAGE__DB_PATH="$dir/existing/db"
  APP="$dir/Test Bundle.app"
  BIN="$APP/Contents/MacOS/Hylla"
  mkdir -p "${BIN%/*}" "$TMPDIR" "$HYLLA_DATA_DIR" "$HOME/Library/Logs/DiagnosticReports" || exit 99
}

check() {
  chmod +x "$BIN" || exit 99
  bash "$HERE/launch-check.sh" "$APP"
}

t_live_program_is_stopped_and_its_private_data_removed() (
  setup
  cat > "$BIN" <<'PROGRAM'
#!/bin/bash
[[ $HYLLA_DATA_DIR == "$TMPDIR"/* && -d $HYLLA_DATA_DIR && -z ${HYLLA_STORAGE__DB_PATH:-} ]] || exit 3
printf '%s\n' "$HYLLA_DATA_DIR" > "$HOME/data-path"
echo "$$" > "$HOME/pid"
for n in {1..21}; do echo "startup line $n"; done
exec sleep 5
PROGRAM
  check > "$HOME/log" || fail "live program rejected"
  for n in {2..21}; do grep -Fxq "startup line $n" "$HOME/log" || fail "missing line $n"; done
  if grep -Fxq 'startup line 1' "$HOME/log"; then fail "printed more than 20 lines"; fi
  read -r pid < "$HOME/pid" || fail "program never started"
  if kill -0 "$pid" 2>/dev/null; then fail "program still running"; fi
  read -r path < "$HOME/data-path" || fail "no private data path"
  test ! -e "$path" || fail "left data behind"
)

t_early_exit_even_zero_fails_with_output_and_only_new_reports() (
  setup
  touch "$HOME/Library/Logs/DiagnosticReports/Hylla-old.ips" || exit 99
  cat > "$BIN" <<'PROGRAM'
#!/bin/bash
echo "$HYLLA_DATA_DIR" > "$HOME/data-path"
echo 'starting up'
echo 'startup stopped' >&2
touch "$HOME/Library/Logs/DiagnosticReports/Hylla-new.ips"
exit 0
PROGRAM
  if check > "$HOME/log" 2>&1; then fail "early exit passed"; fi
  for text in 'starting up' 'startup stopped' Hylla-new.ips; do
    grep -qF "$text" "$HOME/log" || fail "missing $text"
  done
  if grep -qF Hylla-old.ips "$HOME/log"; then fail "reported an old crash"; fi
  read -r path < "$HOME/data-path" || fail "program never started"
  test ! -e "$path" || fail "left data behind"
)

t_refusal_exits_instead_of_waiting_for_a_dialog() (
  setup
  export HYLLA_DESKTOP__REFUSAL_DIALOG=record HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD="$HOME/record"
  cat > "$BIN" <<'PROGRAM'
#!/bin/bash
echo 'Hylla could not start: instance locked' >&2
if [[ ${HYLLA_DESKTOP__REFUSAL_DIALOG:-} == none && -z ${HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD+x} ]]; then
  exit 1
fi
exec sleep 5
PROGRAM
  if check > "$HOME/log" 2>&1; then fail "refusal left waiting for a dialog"; fi
  grep -qF 'instance locked' "$HOME/log" || fail "missing refusal"
)

FAILS=0
COUNT=0
for t in $(declare -F | awk '{ print $3 }' | grep '^t_'); do
  case "$t" in *"${1:-}"*) ;; *) continue ;; esac
  COUNT=$((COUNT + 1))
  if "$t" > "$ROOT/$t.log" 2>&1; then
    echo "PASS $t"
  else
    echo "FAIL $t"
    sed 's/^/    /' "$ROOT/$t.log"
    FAILS=$((FAILS + 1))
  fi
done
echo "$((COUNT - FAILS)) passed, $FAILS failed"
(( COUNT > 0 && FAILS == 0 ))
