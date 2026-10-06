#!/usr/bin/env bash
# Forwards to the one implementation, which agents call directly:
#   python3 -B .claude/tools/lanes.py declare <job> <list> --port <webdriver port>
set -euo pipefail
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
exec python3 -B "$repo/.claude/tools/lanes.py" declare "$@"
