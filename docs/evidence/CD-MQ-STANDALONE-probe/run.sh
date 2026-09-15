#!/bin/sh
# Probe: copied-crate consumer mechanics. Runs cargo only; no file writes; --offline; no socket.
P=/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/probe
unset CARGO_TARGET_DIR
cargo --version
for v in good wsver wsdevdep hylladep; do
  echo "=== $v: cargo metadata --offline (manifest_path count)"
  ( cd "$P/$v/consumer" && cargo metadata --offline --format-version 1 2>&1 | tr ',' '\n' | grep -E '"manifest_path"|error' )
  echo "=== $v: cargo run --offline"
  ( cd "$P/$v/consumer" && cargo run --offline --quiet --target-dir "$P/$v/target"; echo; echo "exit=$?" ) 2>&1 | tail -8
done
