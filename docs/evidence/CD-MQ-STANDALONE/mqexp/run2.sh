#!/bin/sh
# Feature-gated absolute-path Hylla dep (the in-workspace spelling a hylla-search consumer could enable).
set -u
ROOT="$(cd "$(dirname "$0")" && pwd)"
c=feature_gated_hylla
out=$(cargo run --offline --quiet --manifest-path "$ROOT/$c/consumer/Cargo.toml" --target-dir "/private/tmp/claude-501/mqexp-target-$c" 2>&1)
echo "run exit=$? output=[$out]"
echo "--- consumer metadata packages (default features):"
cargo metadata --offline --format-version 1 --manifest-path "$ROOT/$c/consumer/Cargo.toml" 2>&1 | tr ',' '\n' | rg '"manifest_path"'
echo "--- consumer metadata --all-features packages:"
cargo metadata --offline --all-features --format-version 1 --manifest-path "$ROOT/$c/consumer/Cargo.toml" 2>&1 | tr ',' '\n' | rg '"manifest_path"' | rg -c .
echo "--- copied mq --no-deps dependencies (candidate repair recognizer):"
cargo metadata --offline --no-deps --format-version 1 --manifest-path "$ROOT/$c/mq/Cargo.toml" 2>&1 | tr ',' '\n' | rg '"name"|"path"|"optional"' | head -6
echo "--- dev-dep missing path case, copied mq --no-deps:"
cargo metadata --offline --no-deps --format-version 1 --manifest-path "$ROOT/devdep_hylla_path_missing/mq/Cargo.toml" 2>&1 | tr ',' '\n' | rg '"name"|"kind"' | head -4
