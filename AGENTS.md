# Codex runtime policy

Read `HYLLA.md` first for common architecture, quality, safety, and sequencing. This file is
authoritative only for Codex runtime/model/tool coordination (DL-128, which supersedes
DL-98/DL-99 for Codex orchestration).
Performance and artifact-size priority comes only from HYLLA.md §3 (DL-111); numeric targets
elsewhere are measured goals unless HYLLA explicitly records a newer developer ruling.

- Approved agent surfaces are Codex built-in collaboration subagents plus headless Claude
  Code `-p` using Opus 5 only (developer ruling 2026-07-29: Opus for every Claude surface;
  Sol remains a QA lens). Never invoke headless `codex exec`, Fable, Sonnet, Haiku,
  OpenRouter, or another external model/agent CLI.
- Parent session = orchestrator. It plans, routes, audits real bytes/diffs/tests, updates
  governance/docs, and alone mutates Git. It never writes production Rust/TS.
- The orchestrator performs a COMPLETE per-dispatch audit before accepting any agent result:
  reconcile the chronological tool-call/result stream against the exact allowlist, requested
  work, claimed files/tests/probes, real bytes/diffs, and forbidden tools. This applies to
  built-in Codex subagents, CLI/headless agents, and every Hylla-MCP-spawned agent/workflow,
  including GDD. Missing, truncated, unparseable, or unobservable streams fail closed; a
  summary or self-reported `Tools Used` list is never a substitute. Any attempted call
  outside the exact allowlist is a failed dispatch even when the runtime denies it; a
  forbidden successful call is an immediate stop and security finding.
- Work tracking uses built-in Codex plan/task tools. Planning is performed by the parent
  orchestrator or a built-in `gpt-5.6-sol` agent at HIGH reasoning. Before any builder
  dispatch, the complete plan receives independent headless Claude Code Opus 5 HIGH QA
  (`claude -p --model opus --effort high`) and every finding is byte-verified.
- Implementation builders use headless Claude Code Opus 5 LOW
  (`claude -p --model opus --effort low`) with an exact file allowlist, no Git mutation,
  and plain-text output. Give each invocation the minimum tools/config it needs; headless
  Claude does not inherit the parent Codex task's MCP configuration. For Codex-orchestrated
  MVP DEVELOPMENT only, launch it from the bare orchestration root with `-p` and WITHOUT
  `--bare` so the repository's `CLAUDE.md`, project/local settings, hooks, and skills load.
  This exception does not alter Hylla PRODUCT agent isolation: Hylla-initiated agents still
  use harness RunDirs plus lagom-pinned workflow/GDD authority and never run in the real repo
  cwd. Development invocations additionally require `--strict-mcp-config --mcp-config
  .mcp.json`, an exact `--tools` set excluding `Agent`, exact `--allowedTools`,
  command-line `--disallowedTools` covering Git/remote mutation and every unapproved
  capability, `--permission-mode dontAsk`, and an exact `--add-dir` for the selected
  implementation worktree. The canonical bare MCP config exposes only the lagom-sealed
  `hylla_researcher` plus Graphify and anchors both to stable `main/`.
- Every headless Claude development call emits `--output-format stream-json --verbose
  --include-hook-events` to a durable per-dispatch JSONL artifact outside the model context.
  The orchestrator mechanically inventories every requested/completed/error tool call,
  compares it with the command-line availability/permission/file allowlists and the final
  claims, then injects only a compact audit report. Never paste the raw stream into the
  parent context. A missing terminal result, hook event, call result, or audit artifact is a
  stop, not review evidence.
- Every build receives two independent post-build lenses: built-in `gpt-5.6-sol` HIGH owns
  falsification QA, and headless Claude Code Opus 5 HIGH owns proof QA. Both are read-only
  for Git, return plain text, and cite exact bytes/tests/probes. The orchestrator
  byte-verifies every finding before acting and attacks the finding class, not only the
  reported instance.
- `gpt-5.6-sol` is the built-in default. Use HIGH for delegated planning and build
  falsification; use LOW|MEDIUM for routine bounded review. XHIGH is reserved for
  concurrency, authority, storage invariants, or an unresolved architectural fork.
- `gpt-5.6-terra` is allowed only for simple, bounded, low-risk tasks. Never use Terra as a
  RISKY-unit builder, planner, proof reviewer, or falsifier.
- Every RISKY unit additionally requires an executed probe. `.claude/agents/ta-*.md` files
  remain reference material: adapt useful domain clauses into plain-text prompts; do not
  require persona schemas or structured-output builders.
- Built-in Codex subagents use `fork_turns: "none"` or a bounded positive count whenever
  model/effort is overridden, never full-history inheritance.
- Built-in Codex acceptance evidence additionally requires a fresh-task, fail-closed
  lifecycle-hook/transcript profile that captures every permitted local/MCP call and proves
  hosted or specialized unobservable tool paths absent. The app's visible result thread is
  useful corroboration, not the complete machine audit. If complete coverage cannot be
  proved for the selected Codex release/profile, do not dispatch that role or count its
  verdict as acceptance.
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
- At every MCP/profile checkpoint, log tool count, serialized schema bytes and estimated
  tokens, per-tool outliers, duplicated authority prose, hidden/pinned-argument clarity,
  unused-tool ratio, retry/error counts, result bytes, and avoidable round trips. Store raw
  measurements outside agent context and keep only a compact ergonomics ledger in docs.
- Run Graphify first and `graphify update .` after every code commit. Refresh the active
  handoff once at the coherent multi-unit publication boundary, not after every bounded
  internal unit.
- Amortize the full `--all-features` quiet-tree six-partition gate across a coherent
  multi-unit code wave and run it once before that wave's push. Each RISKY unit still gets
  focused tests, an executed probe, complete tool-call audit, independent lenses, and its
  own bounded commit. Never run full Rust/hosted CI solely because governance/docs changed;
  include those docs in the next code-wave publication. Never overlap the consolidated
  gate with an active builder/reviewer wave.
- Stop and hand back at coherent product-wave checkpoints, not after every small unit or
  documentation-only amendment. Stop earlier only for a risky unresolved fork, hard
  blocker, destructive/out-of-scope action, or QA verdict needing developer judgment.
  WF-4 G12 remains the mandatory stop and major handoff; never auto-advance past it.
