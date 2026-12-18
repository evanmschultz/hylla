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
deps_security=$scans
carried=
push_base="
    if [[ $got != "$want" ]]; then
        printf 'paths: %s\nexpected:\n%s\ngot:\n%s\n' "$*" "$want" "$got" >&2
        exit 1
    fi
}

expect false false '' false
expect false false '' false docs/example.txt README.md app/notes.md .hylla/constitutions.json .claude/skills/testing/data .hylla/board/cards.json
expect false true '' false 'app/src/a page.tsx' docs/file.md
expect false true '' false app/package.json app/pnpm-lock.yaml
for path in crates/core/src/lib.rs app/src-tauri/src/main.rs Cargo.toml Cargo.lock app/src-tauri/Cargo.toml mobile/src-tauri/Cargo.lock .cargo/config.toml .config/nextest.toml xtask/fixture.json; do
    expect true false --workspace true "$path"
done
expect true true --workspace true app/src/page.tsx crates/core/lib.rs
for path in .github/workflows/hosted-gate.yml .github/example.md scripts/ci/scope.sh scripts/ci/example.rs unknown app/src-tauri/tauri.conf.json; do
    expect true true --workspace true "$path"
done
