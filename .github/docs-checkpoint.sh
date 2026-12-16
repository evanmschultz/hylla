#!/usr/bin/env bash
set -eu
cd "${DOC_REPORT_DIR:?}"
if [[ -s timeline ]]; then
    printf 'Completed Cargo timeline:\n'
else
    printf 'Partial Cargo observations; exact Cargo timeline unavailable.\n'
fi
if [[ -s counts ]]; then
    IFS= read -r line < counts; printf '%s\n' "$line"
else
    printf 'No fingerprint counts checkpointed.\n'
fi
if [[ -s sample-times ]]; then
    printf 'Sampler times (Unix seconds):'; while IFS= read -r stamp; do printf ' %s' "$stamp"; done < sample-times; printf '\n'
else
    printf 'No sampler timestamps recorded.\n'
fi
if [[ -s timeline ]]; then IFS= read -r line < timeline; printf '%s\n' "$line"; fi
