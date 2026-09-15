#!/bin/sh
# Scratch experiment runner: executes cargo only; every manifest was authored with the Write tool.
set -u
ROOT="$(cd "$(dirname "$0")" && pwd)"
for c in base version_ws lints_ws devdep_tempfile_explicit devdep_tempfile_ws devdep_hylla_path_missing optional_path_missing cfg_windows_path_missing; do
  echo "=== $c"
  out=$(cargo run --offline --quiet --manifest-path "$ROOT/$c/consumer/Cargo.toml" --target-dir "/private/tmp/claude-501/mqexp-target-$c" 2>&1)
  echo "run exit=$? output=[$out]"
  n=$(cargo metadata --offline --format-version 1 --manifest-path "$ROOT/$c/consumer/Cargo.toml" 2>&1 | tr ',' '\n' | rg -c '"manifest_path"')
  echo "metadata manifest_path count=$n"
done
