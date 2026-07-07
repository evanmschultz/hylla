#!/usr/bin/env bash
# Hylla ultracode devcontainer provisioning. Best-effort: warns (does not abort) on
# any single failure so the container still comes up; fix WARNs by hand if they appear.
set -uo pipefail

HYLLA_ROOT=/Users/evanschultz/Documents/Code/hylla
REPO="$HYLLA_ROOT/hylla/polyglot-foundation"
export PATH="$HOME/.local/bin:$(go env GOPATH)/bin:$PATH"

echo "== C toolchain (CGO / tree-sitter via bage) =="
sudo apt-get update -qq && sudo apt-get install -y -qq build-essential pkg-config || echo "WARN: build-essential install failed (CGO/bage will not compile)"

echo "== Wails GUI deps (live-Wails Playwright e2e: webkit2gtk + GTK + virtual display) =="
sudo apt-get install -y -qq libgtk-3-dev libwebkit2gtk-4.1-dev xvfb || echo "WARN: Wails GUI deps failed — live-Wails e2e unavailable in-container (mock-data FE checks still work; do macOS visual QA on host)"

echo "== mage =="
go install github.com/magefile/mage@latest || echo "WARN: mage install failed"

echo "== wails CLI (headless live-Wails Playwright e2e — pin matches go.mod wails/v2) =="
go install github.com/wailsapp/wails/v2/cmd/wails@v2.12.0 || echo "WARN: wails CLI install failed — headless live-Wails e2e unavailable (run: go install github.com/wailsapp/wails/v2/cmd/wails@v2.12.0)"

echo "== uv + graphify (knowledge-graph MCP) =="
curl -LsSf https://astral.sh/uv/install.sh | sh || echo "WARN: uv install failed"
"$HOME/.local/bin/uv" tool install graphifyy || echo "WARN: graphify install failed"

echo "== ta (cascade MCP server) =="
if [ -d "$HYLLA_ROOT/ta/main" ]; then
  ( cd "$HYLLA_ROOT/ta/main" && go install ./... ) || echo "WARN: ta build failed — build it by hand from $HYLLA_ROOT/ta/main"
else
  echo "WARN: ta worktree not at $HYLLA_ROOT/ta/main — ta MCP will not start"
fi

echo "== hylla (product binary, for the hylla MCP server) =="
( cd "$REPO" && go build -o "$(go env GOPATH)/bin/hylla" ./cmd/hylla ) || echo "WARN: hylla build failed"

echo "== Go module cache =="
( cd "$REPO" && go mod download ) || echo "WARN: go mod download failed"

echo "== pnpm + FE deps (resolves @hylla/stil from the mounted sibling worktree) =="
corepack enable && corepack prepare pnpm@latest --activate || echo "WARN: corepack/pnpm setup failed"
( cd "$REPO/ui/frontend" && pnpm install ) || echo "WARN: pnpm install failed (check @hylla/stil mount)"

echo "== Playwright chromium (headless FE structural checks; live-Wails visual QA stays a host/macOS phase) =="
( cd "$REPO/ui/frontend" && pnpm exec playwright install --with-deps chromium ) || echo "WARN: playwright install failed — FE e2e may be limited in-container; do macOS visual QA on host"

echo "== Claude Code CLI (run the ultracode job IN-container) =="
npm install -g @anthropic-ai/claude-code || echo "WARN: claude-code install failed — install by hand: npm i -g @anthropic-ai/claude-code"

echo ""
echo "== verify =="
command -v ta        >/dev/null && echo "ta OK"        || echo "ta MISSING"
command -v hylla     >/dev/null && echo "hylla OK"     || echo "hylla MISSING"
command -v graphify  >/dev/null && echo "graphify OK"  || echo "graphify MISSING"
command -v mage      >/dev/null && echo "mage OK"      || echo "mage MISSING"
command -v gh        >/dev/null && echo "gh OK"        || echo "gh MISSING"
docker ps >/dev/null 2>&1 && echo "docker(DinD) OK" || echo "docker NOT ready (testcontainers/mage check will fail)"
echo ""
echo "post-create complete. If anything is MISSING, fix it then re-run: bash .devcontainer/post-create.sh"
