#!/usr/bin/env bash
# Declare a SHIPPED phone command list on a running LANE TEST desktop.
#
#   declare.sh check <list>                              is <list> shipped?
#   declare.sh apply <list> <webdriver-port> <session-id>
#
# One list ships: `full-app`, crates/hylla-settings/seed/phone_link_full_app.json.
#
# Why it asks the running app and never a flag: widening what a phone may start
# is safe only on a desktop whose data is throwaway. The app answering on the
# WebDriver port says which identifier it was built as, and the process
# listening on that port shows which settings.db it holds. Both must name one
# lane test job: identifier `app.hylla.test.<job>`, and every settings.db it
# holds inside `<scratch root>/hylla-lanetest-<job>/data`, a dir lanetest
# minted for <job>. The installed app (`app.hylla`) and the dev app
# (`app.hylla.dev`) never match.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
# shellcheck source=SCRIPTDIR/webdriver.sh
. "$here/webdriver.sh"

say() { echo "self-pair: $*"; }
refuse() { echo "self-pair: --declare refused: $*" >&2; exit 3; }

seed_of() { # seed_of <list> -> the shipped file holding it
  case $1 in
    full-app) echo "$repo/crates/hylla-settings/seed/phone_link_full_app.json" ;;
    *) refuse "no shipped command list is named '$1'; the one that ships is full-app" ;;
  esac
}

real_dir() { (cd "$1" 2>/dev/null && pwd -P); }

usage="usage: declare.sh check <list> | declare.sh apply <list> <webdriver-port> <session-id>"
case ${1-} in
  check) seed_of "${2-}" >/dev/null; exit 0 ;;
  apply) (( $# == 4 )) || { echo "$usage" >&2; exit 2; } ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
what=$2 port=$3 sid=$4
seed=$(seed_of "$what")
invoke() { wd_invoke "$port" "$sid" "$@"; }

# 1. Who the app answering on the port says it is.
ident=$(invoke 'plugin:app|identifier' | jq -r '.value.view // empty | strings') || ident=""
id_re='^app\.hylla\.test\.([a-z0-9]+(-[a-z0-9]+)*)$'
[[ $ident =~ $id_re ]] ||
  refuse "the desktop on webdriver port $port says it is '${ident:-unknown}', not a lane test app (app.hylla.test.<job>)"
job=${BASH_REMATCH[1]}

# 2. That job's test dir, as lanetest minted it under the declared scratch root.
verdict=$(python3 -B -c '
import os, sys
sys.path.insert(0, sys.argv[1])
import lanetest, reap
job = sys.argv[2]
try:
    root = reap.scratch_root()
    path = lanetest.testdir(job, root)
    why = lanetest.refusal(path, job, root) if os.path.lexists(path) else "does not exist"
except (reap.ReapError, lanetest.LaneTestError) as e:
    path, why = "the lane test dir", str(e)
print(f"no {path}: {why}" if why else "ok " + os.path.join(path, lanetest.DATA))
' "$repo/.claude/tools" "$job")
[[ $verdict == ok\ * ]] || refuse "${verdict#no }"
data=$(real_dir "${verdict#ok }") || refuse "${verdict#ok } is not a directory"

# 3. The process on the port, and every settings.db it holds open.
pid=$(lsof -nP -t -iTCP:"$port" -sTCP:LISTEN) || refuse "no process listens on webdriver port $port"
[[ $pid =~ ^[0-9]+$ ]] || refuse "more than one process listens on webdriver port $port: ${pid//$'\n'/ }"
held=()
while IFS= read -r line; do
  [[ $line == n*/settings.db ]] && held+=("${line#n}")
done < <(lsof -nP -a -p "$pid" -Fn || true)
(( ${#held[@]} )) || refuse "pid $pid on webdriver port $port holds no settings.db open"
for db in "${held[@]}"; do
  [[ $(real_dir "$(dirname "$db")") == "$data" ]] ||
    refuse "pid $pid ($ident) holds $db, outside $data"
done

# 4. The list: the running app's own, which must be this checkout's seed.
shown=$(invoke remote_link_settings_show)
want=$(jq -c . "$seed")
[[ $(jq -c '.value.view.full_app_commands' <<<"$shown") == "$want" ]] ||
  { echo "self-pair: the desktop's whole-app list is not $seed; rebuild it from this checkout" >&2; exit 1; }
was_listening=$(jq '.value.view.listening == true' <<<"$shown")
settings=$(jq -c --argjson c "$want" '(.value.view.settings // .value.view.shipped) + {commands: $c}' <<<"$shown")
saved=$(invoke remote_link_settings_save "{\"settings\":$settings}")
jq -e --argjson c "$want" '.value.view.settings.commands == $c' <<<"$saved" >/dev/null ||
  { echo "self-pair: the save did not hold the list: $saved" >&2; exit 1; }
if [[ $was_listening == true ]] && ! jq -e '.value.view.listening == true' <<<"$saved" >/dev/null; then
  echo "self-pair: the list was saved but the phone link stopped listening: $saved" >&2
  exit 1
fi

say "declared $what on $ident: $(jq length <<<"$want") commands (pid $pid, $data/settings.db)"
jq -r '.[]' <<<"$want" | while IFS= read -r command; do say "  $command"; done
