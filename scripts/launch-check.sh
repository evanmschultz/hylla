#!/bin/bash
# GitHub Mac update only. Run the bundle executable directly so $! is its PID.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true ]] || { echo 'GitHub Actions only' >&2; exit 2; }
program="${1:?usage: launch-check.sh path/to/Hylla.app}/Contents/MacOS/Hylla"
seconds=${LAUNCH_CHECK_SECONDS:-20}
work="$(mktemp -d "${TMPDIR:-/tmp}/launch.XXXXXX")"
pid=
cleanup() {
  if [[ -n $pid ]]; then
    kill -KILL "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

reports() {
  local dir="$HOME/Library/Logs/DiagnosticReports" file
  for file in "$dir"/*.ips "$dir"/*.crash; do
    if [[ -f $file ]]; then printf '%s\n' "${file##*/}"; fi
  done
}
reports > "$work/before"

# A separate database override would bypass the temporary root.
unset HYLLA_STORAGE__DB_PATH
# A refusal must exit, not stay alive waiting for someone to dismiss a dialog.
unset HYLLA_DESKTOP__REFUSAL_DIALOG_RECORD
export HYLLA_DESKTOP__REFUSAL_DIALOG=none
mkdir "$work/data"
HYLLA_DATA_DIR="$work/data" "$program" > "$work/output" 2>&1 &
pid=$!
sleep "$seconds"
if ! kill -0 "$pid" 2>/dev/null; then
  pid=
  echo "Hylla exited before the ${seconds}s launch check. Last output:" >&2
  tail -n 50 "$work/output" >&2
  reports | grep -Fvx -f "$work/before" >&2 || true
  exit 1
fi
tail -n 20 "$work/output"
