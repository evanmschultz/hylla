#!/usr/bin/env bash
# Pull request paths in, changes job outputs out. Never interpolate a path into the plan.
set -euo pipefail
rust=false
frontend=false
packages=
while IFS= read -r path || [[ -n $path ]]; do
    case "$path" in
        .github/* | scripts/ci/*) rust=true; frontend=true ;;
        rust-toolchain.toml | crates/hylla-workflow/src/event.rs | mobile/src-tauri/src/phone_lock.rs)
            rust=true; frontend=true ;;
        *.rs) rust=true ;;
        # Shared app inputs: pull_request_scope_covers_non_rust_and_vitest_inputs guards the map's list.
        app/package.json | app/vite.config.ts | app/playwright.config.ts | \
        app/tests/e2e-bins.ts | app/tests/fixture-bound-protocol.json | \
        app/tests/e2e/fixtures/embedding-declaration.json | app/tests/e2e/settings-algo-models.spec.ts | \
        app/src/lib/remote/rpc-vectors.json | app/src/lib/board-sync-vectors.json | \
        app/src/lib/recovery-purge-vectors.json | app/src/lib/appStore.ts | app/src/lib/hylla/types.ts | \
        app/src/settings/settingLabels.json | app/src/settings/sections/AlgoModelsPanel.tsx | \
        app/src/settings/licences.json | app/src/settings/licence-texts.json | \
        app/src/modules/notices/private-words.json | app/src/modules/markdown/plain-words-vectors.json | \
        app/src/modules/terminal/lib/reattach.ts | app/src/modules/terminal/lib/openedElsewhere.ts | \
        app/src/modules/terminal/lib/terminalNames.ts | app/src/modules/terminal/lib/terminalOwner.ts | \
        app/src/modules/terminal/lib/useTerminalSession.ts | app/src/modules/settings/replayRing.ts | \
        app/src/modules/sidebar/lib/desktopSession.ts | app/src/modules/theme/validateTheme.ts)
            rust=true; frontend=true ;;
        crates/hylla-settings/seed/* | app/src-tauri/* | mobile/src-tauri/* | \
        app/tests/*.md | app/*/fixtures/*.md | app/*/tests/*.md | app/fixtures/*.md | \
        app/*Cargo.toml | app/*Cargo.lock | app/*package.json | app/*pnpm-lock.yaml | app/*pnpm-workspace.yaml)
            rust=true; frontend=true ;;
        app/*) frontend=true ;;
        AGENTS.md | README.md | .claude/* | .hylla/constitutions.json | .hylla/launcher/* | \
        .hylla/explain-kit/* | docs/constitution/* | docs/MVP_EXECUTION_PLAN.md | \
        Cargo.toml | */Cargo.toml | Cargo.lock | */Cargo.lock | \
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
