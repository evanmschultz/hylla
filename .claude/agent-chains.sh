#!/usr/bin/env bash
# .claude/agent-chains.sh — per-role fallback chains.
# Sourced by bin/agent-dispatch.sh at dispatch time.
#
# Each role maps to a function that emits a pipe-delimited tier table on stdout:
#
#   backend | model | opts | wait_max | slots
#
# Fields:
#   backend   ollama-local | codex-exec | claude-native
#             (ollama-cloud removed — no verified cloud model tag in user's plan)
#   model     model tag (qwen2.5-coder:7b, gpt-5.4, opus, haiku, sonnet)
#   opts      backend-specific flags (codex: --sandbox / -c effort=...) or empty
#   wait_max  seconds to wait acquiring a lock slot (Ollama tier only)
#   slots     max concurrent slots for the Ollama tier (4 default; bounded by NUM_PARALLEL)
#
# Lock policy: ONLY the ollama-local tier uses flock-style slot acquisition.
# codex-exec and claude-native dispatch directly — the external API returns
# 429/401 on overload or auth, and any non-zero exit advances the dispatcher
# to the next tier.
#
# Architectural rule (cascade-compliant):
#
#   Builder local model: qwen3-coder:30b (set 2026-05-20 after 7B fabrication
#   findings — see memory feedback_dispatch_7b_fabrication.md).
#
#   The 7B (qwen2.5-coder:7b) was producing fabricated success output via the
#   dispatcher: it emitted plausible Section 0 reasoning + verification-gate
#   claims with ZERO actual tool calls, and the dispatcher's exit-0+nonempty
#   heuristic treated that as success. The 30B coder is dev-installed and
#   actually executes the multi-step build/test/verify flow. Slot count is
#   reduced to 2 because 30B models use ~18GB each — thermal + VRAM budget.
#
#   Builder fallback when the local slot is unavailable: codex (cheap effort),
#   then claude haiku.
#
#   Planning + QA roles never use local Ollama at all — they need stronger
#   reasoning, and the cost of routing to cloud APIs is justified by the
#   smaller volume per cascade.

emit_chain_for_role() {
  case "$1" in
    ta-go-builder|ta-fe-builder)                     chain_builder ;;
    ta-go-planning|ta-fe-planning)                   chain_planning ;;
    ta-go-qa-falsification|ta-fe-qa-falsification)   chain_qa_falsification ;;
    ta-go-qa-proof|ta-fe-qa-proof)                   chain_qa_proof ;;
    ta-closeout)                                     chain_closeout ;;
    *)  echo "" ;;
  esac
}

# --- Builder ---------------------------------------------------------------
# qwen3-coder:30b primary (2026-05-20 swap after 7B fabrication issue).
# 18GB model — slot count 2 (thermal + VRAM budget).
# Fallback is codex (cheap effort), then claude haiku.
chain_builder() {
  cat <<'EOF'
ollama-local|qwen3-coder:30b||30|2
codex-exec|gpt-5.4|--sandbox workspace-write -c model_reasoning_effort=low||
claude-native|haiku||||
EOF
}

# --- Planning --------------------------------------------------------------
# Decomposition needs strong reasoning. Cloud APIs throughout.
chain_planning() {
  cat <<'EOF'
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=medium||
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=low||
claude-native|opus||||
claude-native|sonnet||||
EOF
}

# --- QA Falsification ------------------------------------------------------
# Adversarial reasoning — deepest available.
# Tier 1 uses effort=xhigh (the highest your codex tier exposes; verified
# working with current ChatGPT-tier auth as of 2026-05-19). If you switch
# to a business / API-key tier that exposes gpt-5-codex, swap the tier-1
# model to gpt-5-codex (which is reasoning-specialized and outperforms
# gpt-5.4 at xhigh effort for adversarial tasks).
chain_qa_falsification() {
  cat <<'EOF'
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=xhigh||
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=high||
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=medium||
claude-native|opus||||
claude-native|sonnet||||
EOF
}

# --- QA Proof --------------------------------------------------------------
# Evidence verification. Claude Opus primary; cloud-API fallback only.
chain_qa_proof() {
  cat <<'EOF'
claude-native|opus||||
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=medium||
claude-native|sonnet||||
EOF
}

# --- Closeout -------------------------------------------------------------
# Final coordinator before commit. Claude Opus primary; cloud-API only.
chain_closeout() {
  cat <<'EOF'
claude-native|opus||||
codex-exec|gpt-5.4|--sandbox read-only -c model_reasoning_effort=medium||
claude-native|sonnet||||
EOF
}
