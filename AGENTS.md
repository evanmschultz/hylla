All project instructions live in HYLLA.md — read it first. If anything conflicts, HYLLA.md wins.

## Agent runtime policy (DL-98; current)

- Use only Codex's built-in collaboration subagents. Never invoke headless `codex exec`,
  Anthropic/Claude, OpenRouter, or another external model CLI for repository work.
- `gpt-5.6-sol` is the default subagent. Match its reasoning effort to the work: LOW or
  MEDIUM for routine bounded work, HIGH for complex planning/build/review, and XHIGH only
  when concurrency, authority, storage invariants, or an unresolved architectural fork
  warrants it.
- `gpt-5.6-terra` is allowed only for simple, bounded, low-risk tasks. Never use Terra as
  a RISKY-unit builder, planner, proof reviewer, or falsifier.
- RISKY units require independent built-in Sol proof and falsification reviews at HIGH
  minimum plus an executed probe. Byte-verify every finding before acting.
- `.claude/agents/ta-*.md` persona files are reference material only. Adapt useful domain
  clauses into plain-text built-in-agent prompts; do not invoke Claude workflows or require
  their output schemas.
- Builders return plain text. The parent/orchestrator alone mutates Git history or staging.
- Before reviewing a diff that contains untracked files, the orchestrator runs `git add -N`
  on the exact files so reviewers see them; subagents still never stage.
- Run the full `--all-features` quiet-tree six-partition gate before every push. Never run it
  concurrently with an active builder/reviewer wave.
- After every commit run `graphify update .`; after every workflow refresh the active handoff.
- For the current pending chain, stop and hand back after every green pushed checkpoint.
  WF-4 G12 remains the mandatory stop and major handoff; never auto-advance past it.
