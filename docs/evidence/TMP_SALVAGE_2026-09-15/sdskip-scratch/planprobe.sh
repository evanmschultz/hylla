#!/bin/sh
# Plan-time probe for SD-SKIP; runs in the scratch copy only.
cd /private/tmp/sdskip-scratch || exit 1
export CARGO_TARGET_DIR=/private/tmp/sdskip-target
echo "=== RUN 1: mutant (Cargo.lock removed from SKIPPED_FILENAMES), existing guards ==="
cargo nextest run -p hylla-ingest --lib -E 'test(walk_honors_gitignore_and_skip_list_but_keeps_manifests) + test(skips_lockfiles_vendored_dirs_and_binaries)' --no-fail-fast 2>&1 | tail -60
echo "=== RUN 2: collision probe ==="
cargo nextest run -p hylla-ingest --test planprobe_lock --no-capture 2>&1 | tail -40
echo "=== DONE ==="
