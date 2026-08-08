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
- Our shipped default profile **allowlists** the gated GDD MCP as the only file surface, with
  `hylla_gdd_commit` the only commit surface. **Deny-by-name is NOT a capability boundary** — a
  measured bypass showed a shell-executing tool surviving a `Read,Bash,Grep,Glob` denylist — so the
  default declares an allowlist and Hylla enforces the declaration. Optional
  `hylla gdd install-hooks` pre-commit guard = defense-in-depth. Dirty-git-tree ingest is a
  typed reject by default (explicit `allow_dirty` override) — the declare-and-enforce shape we
  want everywhere.
- Branch confinement: lagom policies pin branch + snapshot/version bounds as fixed tool args
  per spawn, so an agent's declared authority cannot reach other branches (one db, branch as
  filterable; never artifact-copy-per-branch). **Designed, not yet demonstrated — see the status
  note above; "structurally cannot" is exactly the unfalsifiable phrasing we are retiring.**
- Untrusted corpus content is fenced (⟪HYLLA_DATA⟫) before reaching any model prompt.
- Dependency policy: latest stable everything, verified pins in `docs/DEPENDENCIES.md`,
  advisory scanning in CI.

## What we can't promise

Hylla orchestrates agents that run with **your** permissions through **your** harnesses and API
keys — an agent you point at your data can do what you can do. LLM providers you configure see
the content you send them. Local endpoints (Ollama, LM Studio) are trusted at the network
level. Prompt-injection hardening is an evolving defense, not an absolute one.
