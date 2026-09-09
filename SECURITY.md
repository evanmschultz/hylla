# Security Policy

## Reporting a vulnerability

Email **‹CONTACT-ADDRESS-TBD›** (maintainer must set a real, routable address before any public
release — this is a placeholder, not a live inbox). Do not open a public issue. Include:

1. What the issue is and what it lets an attacker do.
2. Steps to reproduce (a small PoC is great).
3. Hylla version, OS, and architecture.

You'll get an acknowledgment within a few days. Credit in release notes unless you prefer to
stay anonymous.

## Supported versions

Pre-1.0: only the latest release receives security fixes.

## In scope

- The Rust workspace (`crates/`): storage, ingest, MCP surface, GDD edit leg, LLM adapters,
  workflow engine and its sandboxed hook runtime.
- The Tauri app (`app/src-tauri/` and its IPC surface).
- Prompt-injection paths: anything that lets corpus content escape the ⟪HYLLA_DATA⟫ fence or
  steer an agent's tool calls.
- The harness-runner isolation boundary (a spawned agent reading config/MCP servers it was not
  given, escaping its lagom-pinned branch/snapshot bounds, bypassing the built-in-tool/git
  deny, or reaching files outside the GDD MCP surface).

## Not in scope

- Bugs in upstream dependencies (bage, libsql, rmcp, pdfium, tauri, rquickjs) — report those
  upstream; tell us too if Hylla's usage makes them exploitable.
- Vulnerabilities in the external agent harnesses themselves (Claude Code, Codex, omp).
- Issues requiring an already-compromised machine or user account.

## What we do to keep things safe

- `cargo xtask ci` merge gate: clippy `-D warnings`, full test suite against real storage.
  The 70% coverage floor is NOT a hard gate locally: when `cargo-llvm-cov` is absent it degrades
  to a reported SKIP (`xtask/src/main.rs:138-145`). The nightly `.github/workflows/coverage.yml`
  IS blocking where it runs.
- No behavioral mocks in storage tests — real embedded libsql, real parsing.
- Workflow hooks run in a capability-scoped, no-JIT JS sandbox (no fs/net/env; ops, memory, and
  time limits).
> **⚠ STATUS OF THE FOUR BULLETS BELOW (2026-08-07, stated rather than implied).** They describe
> Hylla's **shipped default profile and its DESIGN**, not proven runtime behaviour. `hylla-harness`
> and `hylla-workflow` — the crates that would enforce them — currently have **ZERO production
> callers**, so none of these properties is reachable or canary-proven today. They are written here
> as intent; treat any of them as a guarantee only once the isolation canary (ARTICLES F2/F5) is
> green. We would rather understate a security property than publish one we cannot demonstrate.

- Our shipped default profile runs spawned agents headless in isolated directories with generated
  settings and gate-kept MCP servers. **Caveat: `--settings` MERGES rather than replaces, so keys
  the generated file omits still inherit from user/project scope — "their own settings" is a
  target, not a proven property.** Isolation is our default workflow, tested to prove it hardens;
  it is not policy Hylla imposes. Users may run agents wherever they choose (DL-157).
- Lagom gating is dual-purpose by design: context minimality (everything the agent needs) AND
  authority gating (structurally nothing more — reads included). Orchestrators/users minting
  policies correctly IS the security model. **Designed; the gate (`hylla-harness/src/gate.rs`) is
  not yet reached by any production call path.**
- Our shipped default profile routes file access through the gated GDD MCP, with `hylla_gdd_commit`
  as the commit surface. **Deny-by-name is NOT a capability boundary** — a measured bypass showed a
  shell-executing tool surviving a `Read,Bash,Grep,Glob` denylist. **What actually ships today is a
  DENYLIST** (`crates/hylla-harness/src/adapters/claude.rs:38,88`;
  `adapters/omp.rs:60`), which is deliberate and serves CONTEXT MINIMALITY — keeping tools out of an
  agent's context window — **not** authority (DL-197).
  **The context-minimality benefit is CLAUDE-ONLY.** `adapters/omp.rs:52-58`: omp offers no per-tool
  disable, so its denied tools **STAY ADVERTISED** to the model and fail closed at the approval gate.
  On omp the denylist removes nothing from context, and a removal declaration is unenforceable there
  and must fail loud rather than pretend. The authority boundary is the lagom seal plus
  pinned-argument policy, and it is **designed, not yet demonstrated** — see the status note above.
  Dirty-git-tree ingest is a typed reject by default (explicit `allow_dirty` override) — the
  declare-and-enforce shape we want everywhere.
  **REMOVED as an outward claim: an optional `hylla gdd install-hooks` pre-commit guard.** It has
  **zero bytes of implementation** (`rg -in 'install.hook|install_hooks|hooksPath' crates/`
  → no matches) and is filed as roadmap RM16 in `docs/DEFERRED.md`. A security policy must state only
  what exists. **Note the pattern is deliberately narrow: adding `pre-commit` to it returns 8 hits of
  ordinary prose in `crates/hylla-mcp/src/tools/gdd.rs` and would contradict the sentence it is cited
  to support. A reproducible claim whose command does not reproduce is a §1 comms-rigor violation.**
- Branch confinement: lagom policies pin branch + snapshot/version bounds as fixed tool args
  per spawn, so an agent's declared authority cannot reach other branches (one db, branch as
  filterable; never artifact-copy-per-branch). **Designed, not yet demonstrated — see the status
  note above; "structurally cannot" is exactly the unfalsifiable phrasing we are retiring.**
- Untrusted corpus content is fenced (⟪HYLLA_DATA⟫) before reaching any model prompt.
- Dependency policy: latest stable everything; the pins themselves are `Cargo.toml` and
  `Cargo.lock`, and no prose file mirrors them.
  **NOT TRUE AND REMOVED: "advisory scanning in CI."** `rg -in 'cargo-audit|cargo-deny|osv-scanner|rustsec|advisory' .github/workflows/`
  returns **nothing** — no advisory scanner runs anywhere in CI.
  **Do not narrow this to "push CI only":**
  push CI (`ci.yml`) runs env-guard, fmt, clippy and nextest, but `.github/workflows/coverage.yml`
  additionally runs `cargo-llvm-cov` with the 70% floor on a nightly `0 3 * * *` cron plus manual
  dispatch, and is BLOCKING where it runs. Absent = advisory scanning; present = nightly coverage.
  **Also honest about deviation rationale:** HYLLA.md §2 requires every pin that departs from
  latest stable to record its observed failure, rejected alternatives, advisory/yank status and
  re-evaluation trigger in `docs/MVP_DECISIONS_LOG.md`. Which of the workspace's current pins
  actually carry that record has not been audited — a named gap, not a claim.

## What we can't promise

Hylla orchestrates agents that run with **your** permissions through **your** harnesses and API
keys — an agent you point at your data can do what you can do. LLM providers you configure see
the content you send them. Local endpoints (Ollama, LM Studio) are trusted at the network
level. Prompt-injection hardening is an evolving defense, not an absolute one.
