#!/usr/bin/env bash
# Declaration constructs a shell script can carry.
set -euo pipefail

readonly ROOT="${PWD}"
declare -a ITEMS=(one two)
declare -A MAP=([a]=1)
export TOKEN="${HOME}/.token"
local_unused=1

greet() {
  local who="$1"
  echo "hello ${who} in ${ROOT}"
}

function farewell {
  echo "bye $*"
}

dispatch() {
  case "$1" in
    start)
      greet "$2"
      ;;
    stop)
      farewell "$2"
      ;;
    *)
      echo "unknown ${ITEMS[0]} ${MAP[a]}" >&2
      return 1
      ;;
  esac
}

for item in "${ITEMS[@]}"; do
  dispatch start "$item"
done

while read -r line; do
  echo "$line"
done < /dev/null

if [[ -n "${TOKEN}" ]]; then
  dispatch stop "${TOKEN}"
fi

select choice in "${ITEMS[@]}"; do
  echo "$choice"
  break
done

until [[ -e /dev/null ]]; do
  sleep 0
done

trap 'echo trapped' EXIT

result=$(greet world)
printf '%s\n' "${result//o/0}" "$(( 1 + 2 ))"
