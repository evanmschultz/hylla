#!/usr/bin/env bash
# Only this shell owns the write end. Even a hard stop gives the sampler EOF.
proc=$1
shift
exec 9> >(exec python3 -I "${BASH_SOURCE[0]%/*}/sample-docs.py" "$proc" >&2)
"$@" 9>&-
status=$?
exec 9>&-
exit "$status"
