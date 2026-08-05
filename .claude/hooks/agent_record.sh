#!/bin/sh
P="$(cat)"
case "$P" in
  *\"agent_id\"*|*\"agentId\"*) printf "%s" "$P" | exec python3 -S -B "$(dirname "$0")/agent_record.py" ;;
  *) exit 0 ;;
esac
