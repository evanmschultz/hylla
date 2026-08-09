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
- Our shipped default profile routes file access through the gated GDD MCP, with `hylla_gdd_commit`
  as the commit surface. **Deny-by-name is NOT a capability boundary** — a measured bypass showed a
  shell-executing tool surviving a `Read,Bash,Grep,Glob` denylist. **What actually ships today is a
  DENYLIST** (`crates/hylla-harness/src/adapters/claude.rs:38,88`;
  `adapters/omp.rs:60`), which is deliberate and serves CONTEXT MINIMALITY — keeping tools out of an
  agent's context window — **not** authority. **An earlier version of this bullet claimed the default
  "allowlists"; that was false** (corrected 2026-08-09, DL-197).
  **⚠ AND THE CONTEXT-MINIMALITY BENEFIT IS CLAUDE-ONLY — corrected 2026-08-09.** An earlier version
  of this same bullet asserted it for both adapters. `adapters/omp.rs:52-58` states that omp offers
  no per-tool disable: its denied tools **STAY ADVERTISED** to the model and fail closed at the
  approval gate. So on omp the denylist removes nothing from context, and a removal declaration is
  unenforceable there and must fail loud rather than pretend. The authority boundary is the lagom
  seal plus pinned-argument policy, and it is **designed, not yet demonstrated** — see the status
  note above.
  Dirty-git-tree ingest is a typed reject by default (explicit `allow_dirty` override) — the
  declare-and-enforce shape we want everywhere.
  **REMOVED as an outward claim: an optional `hylla gdd install-hooks` pre-commit guard.** It has
  **zero bytes of implementation** (`rg -in 'install.hook|install_hooks|hooksPath' crates/`
  → no matches) and is filed as roadmap RM16 in `docs/DEFERRED.md`. A security policy must state only
  what exists. **(The published pattern was corrected 2026-08-09: it previously also included
  `pre-commit`, which DOES match — 8 hits of ordinary prose in
  `crates/hylla-mcp/src/tools/gdd.rs` — so the command as printed returned matches and contradicted
  the sentence it was cited to support. The narrowed pattern above genuinely returns nothing.
  A reproducible claim whose command does not reproduce is a §1 comms-rigor violation.)**
- Branch confinement: lagom policies pin branch + snapshot/version bounds as fixed tool args
  per spawn, so an agent's declared authority cannot reach other branches (one db, branch as
  filterable; never artifact-copy-per-branch). **Designed, not yet demonstrated — see the status
  note above; "structurally cannot" is exactly the unfalsifiable phrasing we are retiring.**
- Untrusted corpus content is fenced (⟪HYLLA_DATA⟫) before reaching any model prompt.
- Dependency policy: latest stable everything, pins recorded in `docs/DEPENDENCIES.md`.
  **NOT TRUE AND REMOVED: "advisory scanning in CI."** `rg -in 'cargo-audit|cargo-deny|osv-scanner|rustsec|advisory' .github/workflows/`
  returns **nothing** — no advisory scanner runs anywhere in CI. Corrected 2026-08-09.
  **⚠ The "only" clause this bullet first carried was itself FALSE and is corrected 2026-08-09:**
  push CI (`ci.yml`) runs env-guard, fmt, clippy and nextest, but `.github/workflows/coverage.yml`
  additionally runs `cargo-llvm-cov` with the 70% floor on a nightly `0 3 * * *` cron plus manual
  dispatch, and is BLOCKING where it runs. Absent = advisory scanning; present = nightly coverage.
  **Also honest about the ledger itself:** ~17 direct manifest dependencies have no entry in
  `docs/DEPENDENCIES.md` at all (including `focaccia`, the Unicode case-fold crate the trust-path
  boundary runs on), and exactly ONE pin in that file carries the re-evaluation trigger HYLLA.md §2
  makes mandatory per pin. Both are named gaps, not claims.

## What we can't promise

Hylla orchestrates agents that run with **your** permissions through **your** harnesses and API
keys — an agent you point at your data can do what you can do. LLM providers you configure see
the content you send them. Local endpoints (Ollama, LM Studio) are trusted at the network
level. Prompt-injection hardening is an evolving defense, not an absolute one.
