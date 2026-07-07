#!/usr/bin/env bash
# Hylla Rust-rewrite devcontainer provisioning. Best-effort: WARNs (does not abort) on any
# single failure so the container still comes up; fix WARNs by hand and re-run this script.
set -uo pipefail

HYLLA_ROOT=/Users/evanschultz/Developer/hylla
REPO="$HYLLA_ROOT/hylla/main"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

# --- Session-history persistence (the whole point of the named volume) -------------------
# The ~/.claude/projects volume mounts root-owned + empty on first creation. Hand it to
# vscode, then seed the per-project memory dir from the .claude-transfer/ survival copy so
# standing rules + handoff survive even the FIRST boot on a fresh volume.
echo "== persist Claude session history + memory =="
sudo mkdir -p "$HOME/.claude/projects" && sudo chown -R vscode:vscode "$HOME/.claude/projects" || echo "WARN: could not chown ~/.claude/projects"
# Seed both plausible project-key encodings (cwd .../hylla/main resolves differently across
# Claude Code versions); the named volume persists whichever one the runtime actually loads.
if [ -d "$REPO/.claude-transfer/memory" ]; then
  for ENCODED in "-Users-evanschultz-Developer-hylla-hylla" "-Users-evanschultz-Developer-hylla-hylla-main"; do
    MEM_DIR="$HOME/.claude/projects/$ENCODED/memory"
    if [ ! -f "$MEM_DIR/MEMORY.md" ]; then
      mkdir -p "$MEM_DIR" && cp -n "$REPO/.claude-transfer/memory/"* "$MEM_DIR/" 2>/dev/null \
        && echo "seeded memory → $ENCODED" || echo "WARN: memory seed failed for $ENCODED"
    else
      echo "memory already populated for $ENCODED (persisted volume) — no seed"
    fi
  done
fi

# --- C toolchain + native libs (Tauri v2 webview, tree-sitter via bage, pdfium, openssl) --
echo "== apt: build toolchain + Tauri/webkit + e2e deps =="
sudo apt-get update -qq
sudo apt-get install -y -qq \
  build-essential pkg-config curl wget file \
  libssl-dev libxdo-dev \
  libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
  webkit2gtk-driver xvfb \
  || echo "WARN: apt install failed — Tauri build and/or tauri-driver e2e may be unavailable"

# --- Rust toolchain (rust-toolchain.toml pins the channel + components) -------------------
echo "== rust toolchain =="
rustup show || echo "WARN: rustup not on PATH"
rustup component add rustfmt clippy llvm-tools-preview 2>/dev/null || echo "WARN: rustup component add failed"

# --- cargo tooling: gate runner deps + real Tauri e2e driver -------------------------------
# Bootstrap cargo-binstall from crates.io (no piped external installer), then pull prebuilt
# binaries for the heavier gate tools instead of compiling them from source.
echo "== cargo tooling (nextest, llvm-cov, dist, tauri-driver) =="
command -v cargo-binstall >/dev/null || cargo install cargo-binstall --locked \
  || echo "WARN: cargo-binstall install failed — the tools below will compile from source instead"
if command -v cargo-binstall >/dev/null; then
  cargo binstall -y cargo-nextest cargo-llvm-cov cargo-dist tauri-driver \
    || echo "WARN: some cargo tools failed to binstall — retry: cargo binstall cargo-nextest cargo-llvm-cov cargo-dist tauri-driver"
else
  cargo install --locked cargo-nextest cargo-llvm-cov cargo-dist tauri-driver \
    || echo "WARN: some cargo tools failed to install from source"
fi

# --- warm the workspace build cache (persisted registry/git volumes make this stick) ------
echo "== cargo fetch (warm dependency cache) =="
( cd "$REPO" && cargo fetch ) || echo "WARN: cargo fetch failed — check network / git access to hylla-io/bage"

# --- FE toolchain (Tauri app/ frontend) — guarded until app/ exists ----------------------
echo "== pnpm (Tauri v2 + SolidJS FE) =="
corepack enable && corepack prepare pnpm@latest --activate || echo "WARN: corepack/pnpm setup failed"
if [ -d "$REPO/app" ] && [ -f "$REPO/app/package.json" ]; then
  ( cd "$REPO/app" && pnpm install && pnpm exec playwright install --with-deps chromium ) \
    || echo "WARN: FE deps / playwright install failed"
else
  echo "app/ not scaffolded yet — skipping FE deps (re-run this script after the Tauri app lands)"
fi

# --- Claude Code CLI (run the ultracode job IN-container) ---------------------------------
echo "== Claude Code CLI =="
npm install -g @anthropic-ai/claude-code || echo "WARN: claude-code install failed — install by hand: npm i -g @anthropic-ai/claude-code"

# --- graphify (Go-era code-KG MCP; the v2 bake-off reference) ------------------------------
# OPTIONAL and OPT-IN: the v2 "graphify parity" acceptance test compares hylla-rs graph output
# against the existing graphify MCP. It is a Python tool installed via uv. Install it by hand
# when you need the bake-off (confirm the exact PyPI package name first):
#   curl -LsSf https://astral.sh/uv/install.sh | sh
#   uv tool install <graphify-package>

echo ""
echo "== verify =="
command -v cargo         >/dev/null && echo "cargo OK ($(cargo --version))" || echo "cargo MISSING"
command -v cargo-nextest >/dev/null && echo "nextest OK"                    || echo "nextest MISSING"
command -v cargo-llvm-cov>/dev/null && echo "llvm-cov OK"                    || echo "llvm-cov MISSING"
command -v tauri-driver  >/dev/null && echo "tauri-driver OK"               || echo "tauri-driver MISSING (Tauri e2e unavailable)"
command -v gh            >/dev/null && echo "gh OK"                          || echo "gh MISSING"
[ -d "$HOME/.claude/projects" ] && echo "claude session-history volume OK"  || echo "claude volume MISSING"
docker ps >/dev/null 2>&1 && echo "docker(DinD) OK" || echo "docker NOT ready (testcontainers/xtask integration tier will fail)"
echo ""
echo "post-create complete. Session history now persists across rebuilds. Merge gate: cargo xtask ci"
