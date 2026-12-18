#!/usr/bin/env bash
# Pull request paths in, changes job outputs out. Never interpolate a path into the plan.
set -euo pipefail
rust=false
frontend=false
packages=
while IFS= read -r path || [[ -n $path ]]; do
    case "$path" in
        .github/* | scripts/ci/*) rust=true; frontend=true ;;
        *.rs) rust=true ;;
        # Rust reads these app contracts, manifests and fixtures too.
        crates/hylla-settings/seed/* | app/src-tauri/* | mobile/src-tauri/* | app/*.json | app/*.yaml | app/*config.ts | \
        app/tests/* | app/src/lib/appStore.ts | app/src/lib/hylla/types.ts | \
        app/src/settings/sections/AlgoModelsPanel.tsx | \
        app/src/modules/terminal/* | app/src/modules/settings/* | \
        app/src/modules/sidebar/* | app/src/modules/theme/* | app/*/fixtures/* | app/*/tests/*)
            rust=true; frontend=true ;;
        app/*/Cargo.toml | app/*/Cargo.lock | app/Cargo.toml | app/Cargo.lock) rust=true; frontend=true ;;
        app/*) frontend=true ;;
        AGENTS.md | README.md | .claude/* | .hylla/constitutions.json | .hylla/launcher/* | \
        .hylla/explain-kit/* | docs/constitution/* | docs/MVP_EXECUTION_PLAN.md | \
        Cargo.toml | */Cargo.toml | Cargo.lock | */Cargo.lock | rust-toolchain.toml | \
        rustfmt.toml | deny.toml | deny-bans.toml | .cargo/* | .config/* | xtask/* | crates/* | \
        tests/* | */tests/* | fixtures/* | */fixtures/*) rust=true ;;
        scripts/* | mobile/* | .githooks/*) rust=true; frontend=true ;;
        '' | *.md | docs/* | .hylla/board/*) ;;
        *) rust=true; frontend=true ;;
    esac
done
if $rust; then packages=--workspace; fi

# The gate profile applies nextest's default filter; timing has its own nightly run.
selection='{"app":"full","mobile":"full","real_programs":true}'
printf '%s\n' "lint=$rust
test=$rust
test_parts=[1,2,3,4,5,6]
test_packages=$packages
archive_packages=$packages
test_filter=not group(=timing)
frontend_static=$frontend
frontend_unit=$frontend
frontend_selection=$selection
deps_security=$rust
carried=
push_base="
