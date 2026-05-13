#!/usr/bin/env bash
# Hylla audit-allow-extract helper.
#
# Extracts substring entries from .audit-allow.toml for `grep -vF -f` consumption
# by audit sentinels. Source-of-truth is the TOML; this helper exists so sentinels
# can stay simple (grep-based) without needing a TOML parser inline.
#
# Usage:
#   audit-allow-extract.sh                     # all categories, flat substring list
#   audit-allow-extract.sh third_party_versions  # one category
#
# Example sentinel invocation:
#   git diff HEAD SPEC.md | grep -E '^\+.*\b[Vv]2\b' | \
#       grep -vF -f <(workflow/audit-allow-extract.sh)
#
# Requires: python3 with tomllib (Python 3.11+). Hylla's dev environment ships
# with Python 3.11+ as a baseline. If unavailable, fall back to manual TOML read.

set -euo pipefail

# Locate .audit-allow.toml from script directory (workflow/ is one level down
# from worktree root).
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
toml_path="${script_dir}/../.audit-allow.toml"

if [[ ! -f "${toml_path}" ]]; then
    echo "error: .audit-allow.toml not found at ${toml_path}" >&2
    exit 1
fi

category="${1:-}"

python3 - <<PY
import sys
import tomllib

with open("${toml_path}", "rb") as f:
    d = tomllib.load(f)

cat = "${category}"
if cat:
    table = d.get(cat, {})
    entries = table.get("entries", [])
else:
    entries = []
    for v in d.values():
        if isinstance(v, dict):
            entries.extend(v.get("entries", []))

for e in entries:
    print(e)
PY
