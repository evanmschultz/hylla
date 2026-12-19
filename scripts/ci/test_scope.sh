#!/usr/bin/env bash
set -euo pipefail
scope="$(dirname "$0")/scope.sh"

# Compare the complete output consumed by changes, including empty values.
expect() {
    local rust=$1 frontend=$2 packages=$3 scans=$4 got want
    shift 4
    got=$(printf '%s\n' "$@" | bash "$scope")
    want="lint=$rust
test=$rust
test_parts=[1,2,3,4,5,6]
test_packages=$packages
archive_packages=$packages
test_filter=not group(=timing)
frontend_static=$frontend
frontend_unit=$frontend
frontend_selection={\"app\":\"full\",\"mobile\":\"full\",\"real_programs\":true}
deps_security=$scans"
    if [[ $got != "$want" ]]; then
        printf 'paths: %s\nexpected:\n%s\ngot:\n%s\n' "$*" "$want" "$got" >&2
        exit 1
    fi
}

expect false false '' false
expect false false '' false docs/example.txt docs/guide.md notes.md .hylla/board/cards.json
expect false true '' false 'app/src/a page.tsx' docs/file.md app/notes.md
expect false true '' false app/src/modules/terminal/Panel.tsx app/tests/example.ts app/src/words.json
for path in AGENTS.md .hylla/constitutions.json .claude/skills/testing/SKILL.md .claude/rules/example.md \
    docs/constitution/{gate,architecture,preamble,crates}.md docs/MVP_EXECUTION_PLAN.md README.md \
    crates/example/notes.md xtask/notes.md tests/data.md fixtures/doc.md a/tests/b.md a/fixtures/b.md \
    crates/core/src/lib.rs app/src-tauri/src/main.rs Cargo.toml Cargo.lock .cargo/config.toml \
    .config/nextest.toml xtask/fixture.json; do
    expect true false --workspace true "$path"
done
expect true true --workspace true app/src/page.tsx crates/core/lib.rs
for path in .github/gate-map.json .github/workflows/hosted-gate.yml .github/example.md scripts/ci/scope.sh scripts/ci/example.rs \
    crates/hylla-settings/seed/notices.json crates/hylla-settings/seed/lagom_policies.json crates/hylla-settings/seed/notice_read_sync.json \
    crates/hylla-workflow/src/event.rs mobile/src-tauri/src/phone_lock.rs rust-toolchain.toml \
    unknown app/src-tauri/tauri.conf.json app/src-tauri/Cargo.toml mobile/src-tauri/Cargo.lock \
    app/src-tauri/notes.md app/tests/example.md app/src/lib/remote/rpc-vectors.json \
    app/src/modules/notices/private-words.json app/src/settings/settingLabels.json \
    app/src/lib/{board-sync,recovery-purge}-vectors.json app/package.json app/pnpm-lock.yaml \
    app/pnpm-workspace.yaml mobile/pnpm-lock.yaml mobile/package.json; do
    expect true true --workspace true "$path"
done

# Read through the script in a disposable checkout; a broken reader cannot narrow a docs PR.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/scripts/ci" "$tmp/.github" "$tmp/bin"
file="$(dirname "$scope")/../../.github/gate-map.json"
cp "$scope" "$tmp/scripts/ci/"
scope="$tmp/scripts/ci/scope.sh"
map="$tmp/.github/gate-map.json"
closed() {
    PATH="${1:-$PATH}" expect true true --workspace true docs/notes.md 2>"$tmp/error" || { printf '%s\n' "$(<"$tmp/error")" >&2; exit 1; }
    if [[ $(wc -l <"$tmp/error") -ne 1 ]] || ! grep -q '^gate-map:' "$tmp/error"; then
        printf 'expected one gate-map diagnostic: %s\n' "$(<"$tmp/error")" >&2
        exit 1
    fi
}
closed
printf '{' >"$map"
closed
for bad in 'del(.reads)' '.rules[0].effects=["Unknown"]' '.rules[0].effects=[]' '.rules[0].pat={Unknown:"oops"}'; do
    jq "$bad" "$file" >"$map"
    closed
done
# A new name inherits the rule’s PR selection without another edit in scope.sh.
jq '(.rules[] | select(.pat.File == "AGENTS.md").pat.File) = "docs/renamed.md"' "$file" >"$map"
expect true false --workspace true docs/renamed.md
cp "$file" "$map"
ln -s "$(command -v bash)" "$tmp/bin/bash"
for failure in missing nonzero empty; do
    case $failure in
        nonzero) printf '#!/bin/sh\necho partial\nexit 1\n' >"$tmp/bin/jq"; chmod +x "$tmp/bin/jq" ;;
        empty) printf '#!/bin/sh\nexit 0\n' >"$tmp/bin/jq" ;;
    esac
    closed "$tmp/bin"
done
