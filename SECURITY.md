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

- `cargo xtask ci` merge gate: clippy `-D warnings`, full test suite against real storage, 70%
  coverage floor.
- No behavioral mocks in storage tests — real embedded libsql, real parsing.
- Workflow hooks run in a capability-scoped, no-JIT JS sandbox (no fs/net/env; ops, memory, and
  time limits).
- Spawned agents run headless in isolated directories with their own settings and gate-kept MCP
  servers.
- Lagom gating is dual-purpose by design: context minimality (everything the agent needs) AND
  authority gating (structurally nothing more — reads included). Orchestrators/users minting
  policies correctly IS the security model.
- Hylla-spawned agent profiles deny built-in Read/Edit/Write AND raw git; the gated GDD MCP is
  the only file surface and `hylla_gdd_commit` the only commit surface. Optional
  `hylla gdd install-hooks` pre-commit guard = defense-in-depth. Dirty-git-tree ingest is a
  typed reject by default (explicit `allow_dirty` override).
- Branch confinement: lagom policies pin branch + snapshot/version bounds as fixed tool args
  per spawn — agents structurally cannot read or write other branches (one db, branch as
  filterable; never artifact-copy-per-branch).
- Untrusted corpus content is fenced (⟪HYLLA_DATA⟫) before reaching any model prompt.
- Dependency policy: latest stable everything, verified pins in `docs/DEPENDENCIES.md`,
  advisory scanning in CI.

## What we can't promise

Hylla orchestrates agents that run with **your** permissions through **your** harnesses and API
keys — an agent you point at your data can do what you can do. LLM providers you configure see
the content you send them. Local endpoints (Ollama, LM Studio) are trusted at the network
level. Prompt-injection hardening is an evolving defense, not an absolute one.
