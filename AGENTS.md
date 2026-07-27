# Codex runtime policy

Read `HYLLA.md` first for common architecture, quality, safety, and sequencing. This file is
authoritative only for Codex runtime/model/tool coordination (DL-98/DL-99).
Performance and artifact-size priority comes only from HYLLA.md §3 (DL-111); numeric targets
elsewhere are measured goals unless HYLLA explicitly records a newer developer ruling.

- Use only Codex's built-in collaboration subagents. Never invoke headless `codex exec`,
  Anthropic/Claude/Fable/Opus, OpenRouter, or another external model CLI.
- Parent session = orchestrator. It plans, routes, audits real bytes/diffs/tests, updates
  governance/docs, and alone mutates Git. It never writes production Rust/TS.
- Work tracking uses built-in Codex plan/task tools. Use only built-in subagents, never
  user-owned/headless Codex threads for implementation delegation.
- `gpt-5.6-sol` is the default. Use LOW|MEDIUM for routine bounded work, HIGH for complex
  planning/build/review, and XHIGH only when concurrency, authority, storage invariants, or
  an unresolved architectural fork warrants it.
- `gpt-5.6-terra` is allowed only for simple, bounded, low-risk tasks. Never use Terra as a
  RISKY-unit builder, planner, proof reviewer, or falsifier.
- Every dispatch gets proof ∥ falsification review. RISKY units require independent built-in
  Sol proof and falsification at HIGH minimum plus an executed probe. Byte-verify every
  finding before acting; attack the class, not only the reported instance.
- `.claude/agents/ta-*.md` files are reference material only in Codex. Adapt useful domain
  clauses into plain-text prompts; never invoke Claude workflows or require persona schemas.
- Builders return plain text. When overriding model/effort, use `fork_turns: "none"` or a
  bounded positive count, never full-history inheritance.
- Trusted project config registers `hylla_researcher` through lagom after a Codex
  restart/new task; built-in subagents inherit it. Its corpus/settings/blob/audit/WAL state
  is isolated under `.hylla/codex-researcher`; never migrate or point it at the locked
  legacy dogfood DB or future G12 state.
- `hylla_researcher` is strictly non-mutating after MCPR-1: lagom pins
  `hylla_search.reinforce=false`, hides that fixed argument from callers, and the sealed
  allowlist excludes graph/content edits, activation telemetry, ingest, summaries, concepts,
  GDD, and other mutators.
- Orchestrator alone stages. Run `git add -N` on exact untracked files before diff review so
  reviewers see them; subagents remain read-only for Git.
- Split every RISKY unit at planning time if it adds a NodeCore field or touches more than
  four files. Keep scope allowlists matched to file reality.
- Run Graphify first and `graphify update .` after every commit. Refresh the active handoff
  after every workflow.
- Run the full `--all-features` quiet-tree six-partition gate before every push. Never overlap
  it with an active builder/reviewer wave.
- Stop and hand back after every green pushed checkpoint. WF-4 G12 is the mandatory stop and
  major handoff; never auto-advance past it.
