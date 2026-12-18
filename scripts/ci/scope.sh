#!/usr/bin/env bash
# Pull request paths in, changes job outputs out. Never interpolate a path into the plan.
set -euo pipefail
rust=false
frontend=false
packages=
while IFS= read -r path || [[ -n $path ]]; do
    case "$path" in
        .github/* | scripts/ci/*) rust=true; frontend=true ;;
        '' | *.md | docs/* | .claude/skills/* | .claude/rules/* | .hylla/constitutions.json | .hylla/board/*) ;;
        *.rs | Cargo.toml | */Cargo.toml | Cargo.lock | */Cargo.lock | rust-toolchain.toml | \
        rustfmt.toml | deny.toml | deny-bans.toml | .cargo/* | .config/* | xtask/*) rust=true ;;
        app/src-tauri/*) rust=true; frontend=true ;;
        app/*) frontend=true ;;
        *) rust=true; frontend=true ;;
    esac
done
if $rust; then packages=--workspace; fi

# The gate profile applies nextest's default filter; timing has its own nightly run.
cat <<EOF
lint=$rust
test=$rust
test_parts=[1,2,3,4,5,6]
test_packages=$packages
archive_packages=$packages
test_filter=not group(=timing)
frontend_static=$frontend
frontend_unit=$frontend
frontend_selection={"app":"full","mobile":"full","real_programs":true}
deps_security=$rust
carried=
push_base=
EOF
