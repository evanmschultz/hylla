#!/usr/bin/env bash
# Only this shell owns the write end. Even a hard stop gives the sampler EOF.
proc=$1
shift
exec {lifetime}> >(exec python3 -I "${BASH_SOURCE[0]%/*}/sample-docs.py" "$proc" >&2)
sampler=$!
"$@" {lifetime}>&-
status=$?
exec {lifetime}>&-
wait "$sampler" || printf '::warning::Cargo docs sampler unavailable\n' >&2
exit "$status"
