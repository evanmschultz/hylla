# Hylla Development Commands
# https://github.com/casey/just
# Test fixture repo settings (locked to Go fixtures for now).

FIXTURE_DIR := ".test-fixtures"
FIXTURE_GO_NAME := "hylla-fixture-go"
FIXTURE_GO_REPO := "https://github.com/evanmschultz/hylla-fixture-go.git"
FIXTURE_GO2_NAME := "hylla-fixture-go-2"
FIXTURE_GO2_REPO := "https://github.com/evanmschultz/hylla-fixture-go-2.git"
WORKTREE_ROOT := "../hylla.worktrees"
CI_GOFUMPT_VERSION := "v0.9.2"
CI_GOPLS_VERSION := "v0.21.1"
CI_GOLANGCI_LINT_VERSION := "v2.11.4"

# Default recipe to display help
default:
    @just --list --justfile {{ justfile() }}

# Run Hylla (ensures DGraph is running first)
run config="": dgraph-ensure
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ]; then
        if [ -f ".hylla/config.toml" ]; then
            config=".hylla/config.toml"
        fi
    fi
    if [ -n "$config" ]; then
        go run ./cmd/hylla --config "$config"
    else
        go run ./cmd/hylla
    fi

# Run in development mode with debug logging
dev config="": dgraph-ensure
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ]; then
        if [ -f ".hylla/config.toml" ]; then
            config=".hylla/config.toml"
        fi
    fi
    if [ -n "$config" ]; then
        go run ./cmd/hylla --config "$config" --log-level debug
    else
        go run ./cmd/hylla --log-level debug
    fi

# Build the Hylla binary
build:
    go build -o hylla ./cmd/hylla

# Format code with gofumpt
fmt path=".":
    gofumpt -l -w {{ path }}

# Run go vet
vet path="./...":
    go vet {{ path }}

# Run comprehensive linting
lint path="./...":
    golangci-lint run {{ path }}

# Install pinned Go tooling used by CI and local CI-equivalent checks.
ci-install-go-tools:
    #!/usr/bin/env bash
    set -euo pipefail
    echo "Installing gofumpt {{ CI_GOFUMPT_VERSION }}"
    go install mvdan.cc/gofumpt@{{ CI_GOFUMPT_VERSION }}
    echo "Installing gopls {{ CI_GOPLS_VERSION }}"
    go install golang.org/x/tools/gopls@{{ CI_GOPLS_VERSION }}
    echo "Installing golangci-lint {{ CI_GOLANGCI_LINT_VERSION }}"
    go install github.com/golangci/golangci-lint/v2/cmd/golangci-lint@{{ CI_GOLANGCI_LINT_VERSION }}

# Run tests with coverage (testcontainers handles DGraph)
test path="./...":
    #!/usr/bin/env bash
    set -euo pipefail
    path="{{ path }}"
    args=(-cover)
    if [ -n "${HYLLA_TEST_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_P}")
    fi
    if [ -n "${HYLLA_TEST_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_PARALLEL}")
    fi
    go test "$path" "${args[@]}"

# Run tests for a single package with coverage (usage: just test-pkg ./internal/cli).
test-pkg path:
    #!/usr/bin/env bash
    set -euo pipefail
    path="{{ path }}"
    args=(-cover)
    if [ -n "${HYLLA_TEST_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_P}")
    fi
    if [ -n "${HYLLA_TEST_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_PARALLEL}")
    fi
    go test "$path" "${args[@]}"

# Run filtered tests for a single package with coverage (usage: just test-pkg-run ./internal/cli '^TestFoo$').
test-pkg-run path run:
    #!/usr/bin/env bash
    set -euo pipefail
    path="{{ path }}"
    run="{{ run }}"
    args=(-cover -count=1 -run "$run")
    if [ -n "${HYLLA_TEST_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_P}")
    fi
    if [ -n "${HYLLA_TEST_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_PARALLEL}")
    fi
    go test "$path" "${args[@]}"

# Run the repo-delete related package suites for local iteration.
test-delete-flow:
    #!/usr/bin/env bash
    set -euo pipefail
    just test-pkg ./internal/cli/tui
    just test-pkg ./internal/cli

# Run TUI VHS screenshot coverage and keep artifacts in a repo-local directory.
# Usage:
#   just tui-vhs .tmp/vhs-artifacts

# just tui-vhs .tmp/vhs-artifacts TestTUIVHS_RuntimeCoverage
tui-vhs dir=".tmp/vhs-artifacts" run="TestTUIVHS_":
    #!/usr/bin/env bash
    set -euo pipefail
    out="{{ dir }}"
    mkdir -p "$out"
    HYLLA_TUI_VHS=1 HYLLA_TUI_VHS_ARTIFACT_DIR="$out" go test ./internal/cli/tui -run "{{ run }}" -count=1 -v
    echo "VHS artifacts:"
    echo "  Base:  $out"
    find "$out" -maxdepth 2 -type f | sort

# Run deterministic TUI golden snapshots with Bubble Tea teatest helpers.
tui-golden update="":
    #!/usr/bin/env bash
    set -euo pipefail
    args=(-count=1 -run '^TestAppGolden_')
    if [ "{{ update }}" = "1" ]; then
        args+=(-update)
    fi
    go test ./internal/cli/tui "${args[@]}"

# Update deterministic TUI golden snapshot fixtures.
tui-golden-update:
    just tui-golden 1

# Run tests with race detection
test-race path="./...":
    #!/usr/bin/env bash
    set -euo pipefail
    path="{{ path }}"
    args=(-race -cover)
    if [ -n "${HYLLA_TEST_RACE_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_RACE_P}")
    elif [ -n "${HYLLA_TEST_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_P}")
    fi
    if [ -n "${HYLLA_TEST_RACE_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_RACE_PARALLEL}")
    elif [ -n "${HYLLA_TEST_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_PARALLEL}")
    fi
    go test "$path" "${args[@]}"

# Run race tests for a single package (usage: just test-pkg-race ./internal/cli).
test-pkg-race path:
    #!/usr/bin/env bash
    set -euo pipefail
    path="{{ path }}"
    args=(-race -cover)
    if [ -n "${HYLLA_TEST_RACE_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_RACE_P}")
    elif [ -n "${HYLLA_TEST_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_P}")
    fi
    if [ -n "${HYLLA_TEST_RACE_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_RACE_PARALLEL}")
    elif [ -n "${HYLLA_TEST_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_PARALLEL}")
    fi
    go test "$path" "${args[@]}"

# Run filtered race tests for a single package (usage: just test-pkg-race-run ./internal/cli '^TestFoo$').
test-pkg-race-run path run:
    #!/usr/bin/env bash
    set -euo pipefail
    path="{{ path }}"
    run="{{ run }}"
    args=(-race -cover -count=1 -run "$run")
    if [ -n "${HYLLA_TEST_RACE_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_RACE_P}")
    elif [ -n "${HYLLA_TEST_P:-}" ]; then
        args+=(-p "${HYLLA_TEST_P}")
    fi
    if [ -n "${HYLLA_TEST_RACE_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_RACE_PARALLEL}")
    elif [ -n "${HYLLA_TEST_PARALLEL:-}" ]; then
        args+=(-parallel "${HYLLA_TEST_PARALLEL}")
    fi
    go test "$path" "${args[@]}"

# Quick check during development (format, vet, lint, test)
quick path="./...": fmt vet lint test

# Run the core check suite without fixture management or cleanup.
check-core:
    #!/usr/bin/env bash
    set -euo pipefail
    just fmt
    just vet
    just lint
    just test-race & race_pid="$!"
    just build & build_pid="$!"
    wait "$race_pid"
    wait "$build_pid"
    echo "✓ All checks passed"

# Run the CI core check suite with linting included for local/GH parity.
check-core-ci:
    #!/usr/bin/env bash
    set -euo pipefail
    just fmt
    just vet
    just lint
    just test-race & race_pid="$!"
    just build & build_pid="$!"
    wait "$race_pid"
    wait "$build_pid"
    echo "✓ All checks passed"

# Run the complete check suite, then remove fixture repos and any reusable test Dgraph container.

# Also prints UTC start/end timestamps and elapsed seconds.
check:
    #!/usr/bin/env bash
    set -euo pipefail
    keep_test_repos="${HYLLA_KEEP_TEST_REPOS:-}"
    keep_test_dgraph="${HYLLA_KEEP_TEST_DGRAPH:-}"
    start_epoch="$(date +%s)"
    start_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
    echo "[check] start=${start_ts}"
    cleanup() {
        status="$?"
        if [ "$keep_test_repos" != "1" ]; then
            just remove-test-repos
        fi
        if [ "$keep_test_dgraph" != "1" ]; then
            just dgraph-test-clean
        fi
        end_epoch="$(date +%s)"
        end_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
        elapsed="$((end_epoch - start_epoch))"
        echo "[check] end=${end_ts}"
        echo "[check] elapsed_seconds=${elapsed}"
        echo "[check] status=${status}"
        exit "${status}"
    }
    trap cleanup EXIT
    just clone-test-repos
    export HYLLA_FIXTURE_DIR="$(pwd)/{{ FIXTURE_DIR }}"
    export HYLLA_REQUIRE_FIXTURES=1
    just fixture-verify-layout
    just fixture-test-all
    just test-multimodule
    just check-core

# Run the complete CI check suite when linting is provided separately by the workflow.
check-ci:
    #!/usr/bin/env bash
    set -euo pipefail
    keep_test_repos="${HYLLA_KEEP_TEST_REPOS:-}"
    keep_test_dgraph="${HYLLA_KEEP_TEST_DGRAPH:-}"
    start_epoch="$(date +%s)"
    start_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
    echo "[check-ci] start=${start_ts}"
    cleanup() {
        status="$?"
        if [ "$keep_test_repos" != "1" ]; then
            just remove-test-repos
        fi
        if [ "$keep_test_dgraph" != "1" ]; then
            just dgraph-test-clean
        fi
        end_epoch="$(date +%s)"
        end_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
        elapsed="$((end_epoch - start_epoch))"
        echo "[check-ci] end=${end_ts}"
        echo "[check-ci] elapsed_seconds=${elapsed}"
        echo "[check-ci] status=${status}"
        exit "${status}"
    }
    trap cleanup EXIT
    just clone-test-repos
    export HYLLA_FIXTURE_DIR="$(pwd)/{{ FIXTURE_DIR }}"
    export HYLLA_REQUIRE_FIXTURES=1
    just fixture-verify-layout
    just fixture-test-all
    just test-multimodule
    just check-core-ci

# Run the complete check suite with live LLM tests enabled.

# Runs deterministic checks first, then live tests tagged with `llm_live`.
check-llm:
    #!/usr/bin/env bash
    set -euo pipefail
    keep_test_repos="${HYLLA_KEEP_TEST_REPOS:-}"
    keep_test_dgraph="${HYLLA_KEEP_TEST_DGRAPH:-}"
    start_epoch="$(date +%s)"
    start_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
    echo "[check-llm] start=${start_ts}"
    cleanup() {
        status="$?"
        if [ "$keep_test_repos" != "1" ]; then
            just remove-test-repos
        fi
        if [ "$keep_test_dgraph" != "1" ]; then
            just dgraph-test-clean
        fi
        end_epoch="$(date +%s)"
        end_ts="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
        elapsed="$((end_epoch - start_epoch))"
        echo "[check-llm] end=${end_ts}"
        echo "[check-llm] elapsed_seconds=${elapsed}"
        echo "[check-llm] status=${status}"
        exit "${status}"
    }
    trap cleanup EXIT
    just clone-test-repos
    export HYLLA_FIXTURE_DIR="$(pwd)/{{ FIXTURE_DIR }}"
    export HYLLA_REQUIRE_FIXTURES=1
    just fixture-verify-layout
    just fixture-test-all
    just test-multimodule
    status=0
    just check-core & check_core_pid="$!"
    just test-llm-live & test_llm_live_pid="$!"
    wait "$check_core_pid" || status="$?"
    wait "$test_llm_live_pid" || status="$?"
    exit "$status"

# Run only live LLM tests behind the `llm_live` build tag.
# Usage: just test-llm-live

# Usage: just test-llm-live .hylla/config.toml
test-llm-live config="": clone-test-repos
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ] && [ -f ".hylla/config.toml" ]; then
        config=".hylla/config.toml"
    fi
    if [ -z "$config" ]; then
        echo "HYLLA_CONFIG or .hylla/config.toml is required for live LLM tests"
        exit 1
    fi
    export HYLLA_FIXTURE_DIR="$(pwd)/{{ FIXTURE_DIR }}"
    export HYLLA_REQUIRE_FIXTURES=1
    echo "HYLLA_CONFIG=$config"
    go run ./cmd/hylla --config "$config" llm-config
    HYLLA_CONFIG="$config" HYLLA_LLM_LIVE=1 go test -tags llm_live ./internal/cli -run 'TestFantasyLiveProviders|TestMCP_Live' -count=1 -v

# Run one filtered set of live LLM tests behind the `llm_live` build tag.
# Usage: just test-llm-live-run '^TestMCP_LiveSummary_Deterministic_(NestedModule|MultiSegmentNestedModule)$'
test-llm-live-run run config="": clone-test-repos
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    run="{{ run }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ] && [ -f ".hylla/config.toml" ]; then
        config=".hylla/config.toml"
    fi
    if [ -z "$config" ]; then
        echo "HYLLA_CONFIG or .hylla/config.toml is required for live LLM tests"
        exit 1
    fi
    export HYLLA_FIXTURE_DIR="$(pwd)/{{ FIXTURE_DIR }}"
    export HYLLA_REQUIRE_FIXTURES=1
    echo "HYLLA_CONFIG=$config"
    go run ./cmd/hylla --config "$config" llm-config
    HYLLA_CONFIG="$config" HYLLA_LLM_LIVE=1 go test -tags llm_live ./internal/cli -run "$run" -count=1 -v

# Run checks without live LLM tests (default behavior).
check-no-llm: check

# CI entrypoint for tests (clones fixtures, runs checks, cleans up).
ci-check: check

# Run a clean inspect ingest into a reusable Dgraph container for UI inspection.

# NOTE: This is the preferred way to preserve a graph for Ratel (includes summaries/embeddings).
inspect-graph config="": clone-test-repos dgraph-test-clean
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ]; then
        if [ -f ".hylla/config.toml" ]; then
            config=".hylla/config.toml"
        fi
    fi
    echo "Starting inspect Dgraph container..."
    docker run -d --name hylla-dgraph-test -p 0:8080 -p 0:9080 dgraph/standalone:v25.1.0 >/dev/null
    http_port="$(docker port hylla-dgraph-test 8080 | head -n1 | sed 's/.*://')"
    grpc_port="$(docker port hylla-dgraph-test 9080 | head -n1 | sed 's/.*://')"
    echo "Waiting for Dgraph on ${http_port}..."
    for _ in 1 2 3 4 5; do
        if curl -sf "http://localhost:${http_port}/health" >/dev/null; then
            break
        fi
        sleep 2
    done
    if [ -n "$config" ]; then
        HYLLA_DGRAPH_ADDR="localhost:${grpc_port}" go run ./cmd/hylla --config "$config" inspect --enrich --repo-dir "{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}"
    else
        HYLLA_DGRAPH_ADDR="localhost:${grpc_port}" go run ./cmd/hylla inspect --enrich --repo-dir "{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}"
    fi
    echo "Dgraph HTTP endpoint: http://localhost:${http_port}"
    echo "Dgraph gRPC address: localhost:${grpc_port}"
    echo "Ratel UI: http://localhost:8000 (set endpoint to http://localhost:${http_port})"

# Run inspect ingest with enrichment enabled (requires provider API keys from config).

# Optional: pass summary_provider=<provider_ref> to override the summary provider.
inspect-graph-llm summary_provider="openai" config="": clone-test-repos dgraph-test-clean
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ]; then
        if [ -f ".hylla/config.toml" ]; then
            config=".hylla/config.toml"
        fi
    fi
    provider="{{ summary_provider }}"
    echo "Starting inspect Dgraph container..."
    docker run -d --name hylla-dgraph-test -p 0:8080 -p 0:9080 dgraph/standalone:v25.1.0 >/dev/null
    http_port="$(docker port hylla-dgraph-test 8080 | head -n1 | sed 's/.*://')"
    grpc_port="$(docker port hylla-dgraph-test 9080 | head -n1 | sed 's/.*://')"
    echo "Waiting for Dgraph on ${http_port}..."
    for _ in 1 2 3 4 5; do
        if curl -sf "http://localhost:${http_port}/health" >/dev/null; then
            break
        fi
        sleep 2
    done
    if [ -n "$config" ]; then
        HYLLA_DGRAPH_ADDR="localhost:${grpc_port}" go run ./cmd/hylla --config "$config" inspect --enrich --summary-provider "$provider" --repo-dir "{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}"
    else
        HYLLA_DGRAPH_ADDR="localhost:${grpc_port}" go run ./cmd/hylla inspect --enrich --summary-provider "$provider" --repo-dir "{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}"
    fi
    echo "Dgraph HTTP endpoint: http://localhost:${http_port}"
    echo "Dgraph gRPC address: localhost:${grpc_port}"
    echo "Ratel UI: http://localhost:8000 (set endpoint to http://localhost:${http_port})"

# Backwards-compatible alias (deprecated): preserve now means inspect only.
check-preserve: inspect-graph

# Generate test coverage report
coverage path="./...":
    go test {{ path }} -coverprofile=coverage.out
    go tool cover -html=coverage.out -o coverage.html
    @echo "Coverage report generated: coverage.html"
    @go clean -cache

# Clean up generated files
clean: dgraph-stop
    rm -f coverage.out coverage.html
    rm -f hylla
    go clean -cache

# Verify and tidy module dependencies
mod-tidy:
    go mod tidy
    go mod verify

# DGraph Management Commands
# ===========================

# Ensure DGraph is running (idempotent)
dgraph-ensure:
    @docker ps | grep -q hylla-dgraph || just dgraph-start

# Start DGraph container
dgraph-start:
    @echo "Starting DGraph..."
    @if docker ps -a --format '{{{{.Names}}}}' | grep -q '^hylla-dgraph$$'; then \
        echo "Found existing container. Starting..."; \
        docker start hylla-dgraph; \
    else \
        docker run -d --name hylla-dgraph \
            -p 8080:8080 -p 9080:9080 \
            -v hylla-dgraph-data:/dgraph \
            --restart unless-stopped \
            dgraph/standalone:latest; \
    fi
    @echo "Waiting for DGraph to be ready..."
    @sleep 5
    @curl -sf http://localhost:8080/health >/dev/null && echo "✓ DGraph is ready" || echo "⚠ DGraph may still be starting"

# Start Ratel UI (Dgraph browser)
ratel-start:
    @echo "Starting Ratel..."
    @if docker ps -a --format '{{{{.Names}}}}' | grep -q '^hylla-ratel$$'; then \
        echo "Found existing Ratel container. Starting..."; \
        docker start hylla-ratel; \
    else \
        docker run -d --name hylla-ratel \
            -p 8000:8000 \
            --restart unless-stopped \
            dgraph/ratel:latest; \
    fi

# Stop Ratel UI
ratel-stop:
    @echo "Stopping Ratel..."
    @docker stop hylla-ratel 2>/dev/null || true

# Start Dgraph + Ratel and run the MCP server (Streamable HTTP).
mcp-dev config="": dgraph-ensure ratel-start
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{ config }}"
    if [ -z "$config" ]; then
        config="${HYLLA_CONFIG:-}"
    fi
    if [ -z "$config" ] && [ -f ".hylla/config.toml" ]; then
        config=".hylla/config.toml"
    fi
    if [ -z "$config" ]; then
        echo "HYLLA_CONFIG or .hylla/config.toml is required to run MCP"
        exit 1
    fi
    go run ./cmd/hylla --config "$config" mcp --transport streamablehttp --listen :8090 --endpoint /mcp

# Stop DGraph container
dgraph-stop:
    @echo "Stopping DGraph..."
    @docker stop hylla-dgraph 2>/dev/null || true

# View DGraph logs
dgraph-logs:
    docker logs -f hylla-dgraph

# Clean restart of DGraph (wipes all data)

# WARNING: This removes the container and persistent data volume.
dgraph-clean: dgraph-stop
    @echo "Cleaning DGraph data..."
    @docker rm hylla-dgraph 2>/dev/null || true
    @docker volume rm hylla-dgraph-data 2>/dev/null || true

# Remove the reusable test Dgraph container if it exists (safe for normal dev Dgraph).
dgraph-test-clean:
    @docker rm -f hylla-dgraph-test 2>/dev/null || true

# Worktree helpers (optional)
# ===========================

# Print the default worktree root. Override per-recipe with worktree_root=...
worktree-root:
    @echo "{{ WORKTREE_ROOT }}"

# List all worktrees.
worktree-list:
    @git worktree list

# Add a new branch in a new worktree (optionally from a start point).
worktree-add branch worktree_root="{{WORKTREE_ROOT}}" start_point="":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    start_point="{{ start_point }}"
    mkdir -p "$root"
    if [ -n "$start_point" ]; then
        git worktree add -b "$branch" "$root/$branch" "$start_point"
    else
        git worktree add -b "$branch" "$root/$branch"
    fi

# Add an existing local branch in a new worktree.
worktree-add-existing branch worktree_root="{{WORKTREE_ROOT}}":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    mkdir -p "$root"
    git worktree add "$root/$branch" "$branch"

# Add a remote-tracking branch in a new worktree.
worktree-add-remote branch remote="origin" worktree_root="{{WORKTREE_ROOT}}":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    remote="{{ remote }}"
    mkdir -p "$root"
    git worktree add --track -b "$branch" "$root/$branch" "$remote/$branch"

# Add a detached worktree for review or exploration.
worktree-add-detach name commit worktree_root="{{WORKTREE_ROOT}}":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    name="{{ name }}"
    commit="{{ commit }}"
    mkdir -p "$root"
    git worktree add --detach "$root/$name" "$commit"

# Lock a worktree to prevent prune/move/remove. Optional reason.
worktree-lock branch worktree_root="{{WORKTREE_ROOT}}" reason="":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    reason="{{ reason }}"
    if [ -n "$reason" ]; then
        git worktree lock "$root/$branch" --reason "$reason"
    else
        git worktree lock "$root/$branch"
    fi

# Unlock a worktree.
worktree-unlock branch worktree_root="{{WORKTREE_ROOT}}":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    git worktree unlock "$root/$branch"

# Move a worktree to a new location.
worktree-move branch new_path worktree_root="{{WORKTREE_ROOT}}":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    new_path="{{ new_path }}"
    git worktree move "$root/$branch" "$new_path"

# Remove a worktree (requires clean worktree unless forced).
worktree-remove branch worktree_root="{{WORKTREE_ROOT}}":
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ worktree_root }}"
    branch="{{ branch }}"
    git worktree remove "$root/$branch"

# Prune stale worktree metadata.
worktree-prune:
    @git worktree prune

# Repair worktree administrative files (useful after manual moves).
worktree-repair:
    @git worktree repair

# Test fixture repo helpers
# =========================
# Clone the Go fixture repo into the ignored test fixture directory.

# This keeps fixture history out of the main repo while staying local for tests.
clone-test-repos:
    @mkdir -p {{ FIXTURE_DIR }}
    @if [ ! -d "{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}/.git" ]; then \
        echo "Cloning {{ FIXTURE_GO_NAME }}..."; \
        git clone {{ FIXTURE_GO_REPO }} "{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}"; \
    else \
        echo "{{ FIXTURE_GO_NAME }} already present"; \
    fi
    @if [ ! -d "{{ FIXTURE_DIR }}/{{ FIXTURE_GO2_NAME }}/.git" ]; then \
        echo "Cloning {{ FIXTURE_GO2_NAME }}..."; \
        git clone {{ FIXTURE_GO2_REPO }} "{{ FIXTURE_DIR }}/{{ FIXTURE_GO2_NAME }}"; \
    else \
        echo "{{ FIXTURE_GO2_NAME }} already present"; \
    fi
    @just fixture-deps-all

# Remove all cloned fixture repos (fixture worktrees only, no main repo data).
remove-test-repos:
    @rm -rf "{{ FIXTURE_DIR }}"

# Refresh fixture repos by removing and recloning (use after fixture history changes).
refresh-test-repos: remove-test-repos clone-test-repos

# List the configured fixture repos one per line.
fixture-list:
    @printf '%s\n' {{ FIXTURE_GO_NAME }} {{ FIXTURE_GO2_NAME }}

# List discovered Go module roots for one fixture repo (usage: just fixture-modules repo).
fixture-modules repo:
    #!/usr/bin/env bash
    set -euo pipefail
    repo_dir="{{ FIXTURE_DIR }}/{{ repo }}"
    cd "$repo_dir"
    find . -name go.mod -not -path './.git/*' -not -path '*/vendor/*' -not -path '*/node_modules/*' -print \
        | sed -e 's#^\./##' -e 's#/go.mod$##' -e 's#^go.mod$#.#' \
        | LC_ALL=C sort

# Prefetch fixture dependencies (usage: just fixture-deps repo).
# Uses tolerant dependency discovery so missing/optional fixture imports don't fail repo checks.

# '-e' keeps listing even when some imports cannot be resolved in the current environment.
fixture-deps repo:
    #!/usr/bin/env bash
    set -euo pipefail
    repo_dir="{{ FIXTURE_DIR }}/{{ repo }}"
    while IFS= read -r module; do
        [ -n "$module" ] || continue
        module_dir="$repo_dir"
        if [ "$module" != "." ]; then
            module_dir="$repo_dir/$module"
        fi
        echo "Prefetching {{ repo }} dependencies in ${module}..."
        GOWORK=off go -C "$module_dir" list -e -test -deps ./... >/dev/null
    done < <(just fixture-modules "{{ repo }}")

# Run fixture repo tests (usage: just fixture-test repo).
fixture-test repo:
    #!/usr/bin/env bash
    set -euo pipefail
    repo_dir="{{ FIXTURE_DIR }}/{{ repo }}"
    while IFS= read -r module; do
        [ -n "$module" ] || continue
        module_dir="$repo_dir"
        if [ "$module" != "." ]; then
            module_dir="$repo_dir/$module"
        fi
        echo "Testing {{ repo }} module ${module}..."
        GOWORK=off go -C "$module_dir" test ./...
    done < <(just fixture-modules "{{ repo }}")

# Prefetch dependencies for every configured fixture repo.
fixture-deps-all:
    #!/usr/bin/env bash
    set -euo pipefail
    while IFS= read -r repo; do
        [ -n "$repo" ] || continue
        just fixture-deps "$repo"
    done < <(just fixture-list)

# Run tests for every configured fixture repo.
fixture-test-all:
    #!/usr/bin/env bash
    set -euo pipefail
    while IFS= read -r repo; do
        [ -n "$repo" ] || continue
        just fixture-test "$repo"
    done < <(just fixture-list)

# Verify canonical fixture layout assumptions before running fixture-backed suites.
fixture-verify-layout:
    #!/usr/bin/env bash
    set -euo pipefail
    repo1="{{ FIXTURE_DIR }}/{{ FIXTURE_GO_NAME }}"
    repo2="{{ FIXTURE_DIR }}/{{ FIXTURE_GO2_NAME }}"
    for module in "." "codec" "x/clock"; do
        module_dir="$repo2"
        if [ "$module" != "." ]; then
            module_dir="$repo2/$module"
        fi
        test -f "$module_dir/go.mod"
    done
    test -f "$repo2/go.work"
    grep -q 'github.com/evanmschultz/hylla-fixture-go-2/pkg/ping' "$repo1/pkg/remote/remote.go"
    grep -q 'github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label' "$repo1/pkg/remote/remote.go"
    grep -q 'github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen' "$repo1/pkg/remote/remote.go"

# Run the deterministic Hylla suites that cover multi-module fixture behavior.
test-multimodule:
    #!/usr/bin/env bash
    set -euo pipefail
    just test-pkg ./internal/testutil
    just test-pkg ./internal/cli

# Commit changes inside a fixture repo (usage: just fixture-commit repo \"message\").

# This stages all fixture changes and commits within the fixture repo only.
fixture-commit repo message:
    @git -C "{{ FIXTURE_DIR }}/{{ repo }}" add -A
    @git -C "{{ FIXTURE_DIR }}/{{ repo }}" commit -m "{{ message }}"

# Push changes from a fixture repo (usage: just fixture-push repo).
# Run from the fixture repo to avoid touching the main repo Git state.

# Sets upstream on first push to reduce manual setup.
fixture-push repo:
    @git -C "{{ FIXTURE_DIR }}/{{ repo }}" push -u origin HEAD

# Check DGraph health
dgraph-health:
    @curl -sf http://localhost:8080/health && echo "✓ DGraph is healthy" || echo "✗ DGraph is not responding"

# Aliases for common operations

alias t := test
alias tr := test-race
alias c := check
alias q := quick
alias f := fmt
alias l := lint
alias b := build
alias r := run
alias d := dev
