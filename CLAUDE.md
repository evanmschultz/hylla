@HYLLA.md

# Claude Code runtime policy

`HYLLA.md` governs common architecture, quality, safety, and sequencing. This file is
authoritative for Claude Code workflow/model/tool coordination (DL-81/DL-99). Do not import
Codex-only dispatch rules from `AGENTS.md`.
Performance and artifact-size priority comes only from HYLLA.md §3 (DL-111); numeric targets
elsewhere are measured goals unless HYLLA explicitly records a newer developer ruling.

## Workflow orchestration

- Parent session = orchestrator. All other roles run through the Workflow tool as
  build→adversarial-review pipelines. Never call `Agent(subagent_type:'ta-*')` directly; wrap
  even one task in a one-item Workflow.
- Personas live in `.claude/agents/ta-*.md`; their `tools:` frontmatter is a hard allowlist.
  The registry loads from session cwd. Bare-root sessions use the `.claude/agents` symlink to
  `main/.claude/agents`. If `agentType:'ta-*'` is unavailable, use `general-purpose` and inline
  the persona clauses.
- Parent/orchestrator never writes production Rust/TS. It plans, routes, audits the actual
  tool-call stream and real bytes/diffs/tests, updates governance/docs, and alone mutates Git.
- Work tracking uses TaskCreate/TaskUpdate/TaskList.
- For the current pending chain, stop and hand back after every green pushed checkpoint.
  Also stop for an unresolved design fork, hard blocker, destructive/outward action, or QA
  verdict needing a human ruling. WF-4 G12 is the mandatory stop and major handoff.
- Every dispatch receives parallel proof ∥ falsification review. A self-reported PASS without
  the required edits/tests/tool calls is not a pass. Read `.claude/agent-audits/*.toon`; zero
  Graphify-first calls is a process violation.
- **REFUTER VERDICTS MUST BE SEVERITY-GATED (DL-139, 2026-07-29).** Never ask for a bare
  PASS/REFUTED with "default to REFUTED when uncertain" AND a recital of past failures: that
  combination guarantees REFUTED regardless of severity, and a label that is always REFUTED
  carries ZERO information. Observed 2026-07-29: a 14-agent lagom wave returned 8/8 REFUTED,
  yet severity triage found only 6 MAJOR items across all 8 reports, 5 of them documentation or
  CI prose, and exactly ONE a code-design defect. The orchestrator recovered the signal only by
  re-analysing the reports afterwards. Require instead: line 1 = `BLOCKING` (a correctness,
  security, data-safety, or evidence-integrity defect that must not ship) or `NON-BLOCKING`
  (real but registerable: doc/prose/citation/nit), line 2 = the single most severe finding, then
  findings each tagged MAJOR|MINOR|NIT. "Default to skeptical" is still right; keep the
  adversarial instruction and drop the pre-committed label. The orchestrator triages by severity
  and may accept a unit with NON-BLOCKING findings registered as follow-ups — an endless
  doc-refinement loop is itself a failure mode, not diligence.
- **Audit delivery is SWEEP-FIRST (DL-134, 2026-07-29).** `SubagentStop` does NOT fire for
  Workflow-spawned children, and a bare-root session without `.claude/settings.json` loads no
  hooks at all — both failures are SILENT (no `.toon`, no error line). Never infer "no audit
  file" means "no findings". After EVERY Workflow, run
  `python3 -B main/.claude/hooks/agent_audit.py --sweep <transcriptDir>` on the run directory
  reported by the Workflow tool; it exits 1 when a target yields no transcript, so a silent
  miss cannot read as success. Audits and the error log always land in `main/.claude/`
  regardless of session cwd. Hook delivery is a convenience; the sweep is the invariant.
- Apply `HYLLA.md` §5's COMPLETE tool-call audit to every Workflow/Agent child and to any
  headless Claude run: reconcile the full chronological call/result stream with persona,
  permission, file, and task allowlists plus claimed bytes/tests. Missing or unobservable
  stream evidence fails closed; `.toon` and final `Tools Used` summaries are indexes to
  verify, never substitutes for the source stream. Attempting any tool outside the exact
  allowlist fails the dispatch even when permission enforcement denies the call.
- Builders return plain text—never schemas (K5 retry-cap failure). Structured schemas may be
  used for QA only; reject placeholder/stub values such as `test`, `a`, or `b`.
- Before diff review, the orchestrator runs `git add -N` on exact untracked files. Byte-verify
  every Sol finding before acting. Split a RISKY unit at planning time if it adds a NodeCore
  field or touches more than four files; keep scope allowlists matched to file reality.
- Never run the workspace `nextest --all-features` gate alongside a builder wave. Gate a quiet
  tree in the six foreground partitions from the active handoff before every push.
- Run Graphify first, `graphify update .` after every commit, and refresh the active handoff
  after every workflow.

## Personas and model tiers

```toon
personas[5]{role,rs,fe}:
  planning,ta-rs-planning,ta-fe-planning
  qa-proof,ta-rs-qa-proof,ta-fe-qa-proof
  qa-falsification,ta-rs-qa-falsification,ta-fe-qa-falsification
  builder,ta-rs-builder,ta-fe-builder
  closeout,ta-closeout,ta-closeout
build_tiers[3]{tier,use}:
  fable,"DL-138 (2026-07-29, dev): PLANNING and PLAN-PROOF QA only. Owns unit decomposition, file-scope/allowlist derivation, dependency+fence ordering, RISKY-split decisions, and the proof-QA pass over a PLAN before any builder dispatch. Plan QA verifies the plan itself: do the named files/symbols EXIST at the cited paths, is the scope achievable inside the cap, are prerequisites and integration fences right, is acceptance falsifiable. RISKY plans = HIGH|XHIGH"
  opus,"DEFAULT for EXECUTION and post-build review: builders, BUILD proof QA, falsification, closeout, design forks, cross-unit synthesis, milestone review, research. Effort carries the risk gradient: RISKY = HIGH|XHIGH, routine = LOW|MEDIUM"
  BANNED,"NEVER sonnet, haiku, or luna—no exceptions"
codex_lens[2]{model,use}:
  sol,"headless codex falsification lens: HIGH on every RISKY unit, LOW on routine units; mandatory independent lens against same-family blind spots"
  terra,"review/consult lens at HIGH by default; use opus when the unit is small"
hylla_internal_agent_tiers[2]{task,model}:
  summaries,"terra or opus @ LOW reasoning"
  "concepts/dedup/ingest/e2e-testing","terra or opus @ HIGH or XHIGH by corpus/unit size"
research_tiers[1]{tier,use}:
  opus,"DL-133: sole research tier. Version checks, documentation lookup, multi-source research, comparisons with a recommendation. CONSEQUENCE-triggered work (output landing in DEPENDENCIES.md, SPEC, or a developer ruling) raises EFFORT to HIGH|XHIGH, never the model"
```

Planner recommends tier; orchestrator ratifies it at dispatch; no self-escalation. Effort is
orthogonal. Research dispatches always pass an explicit model and include tool-call-per-claim,
quote-actual, verify-existence, block-not-invent, and self-audit clauses.

**Fable plans, Opus executes (DL-138).** Every non-trivial unit gets a Fable PLAN plus a Fable
PLAN-PROOF-QA pass before the first Opus builder is dispatched. The plan-QA pass exists to catch
what a builder cannot: a file allowlist naming a path that DOES NOT EXIST (this shipped a failed
dispatch on 2026-07-29 — `crates/lagom-proxy/src/discover.rs` and `.../merge.rs` were both
fabricated paths carried over from a review's citations; the real crates were `lagom-config` and
`lagom-core`). Plan QA MUST byte-verify every cited path, symbol, and line before the plan is
ratified. Build proof QA and falsification stay on Opus; Sol remains the cross-family lens.

Before every RISKY dispatch, confirm BOTH lenses are live: Fable has usable credits (it owns the
plan and plan-QA gate) and headless Codex/Sol authenticates from a fresh `~/.codex/auth.json`.
Sol is the ONLY cross-family lens, so never resume a RISKY chain without it — same-family
Opus-vs-Opus review has a proven blind spot.
A RISKY unit requires: Fable plan + Fable plan-proof-QA → Opus builder → Opus HIGH|XHIGH
falsification + Sol HIGH + an executed probe. Routine work uses a Fable plan (may be brief) →
Opus LOW|MEDIUM + Sol LOW.

## Git and runtime enforcement

- Orchestrator is the sole actor for add/stage/commit/push/merge/rebase/reset/checkout/branch/
  tag/stash/restore/mv. Subagents may only read diff/status/log/show.
- `.claude/hooks/subagent_gate.py`, persona allowlists, spawn clauses, and orchestrator stream
  audit enforce the Claude runtime boundary.
- Never push without explicit request. Commit subjects use conventional
  `type(scope): message`, lowercase except proper nouns/acronyms, about 72 characters maximum.

## Claude runtime recovery and gotchas

- On restart: `git status`; `git log --oneline -20`; TaskList; reread `HYLLA.md`,
  `docs/HANDOFF_NEXT_SESSION.md` §0-NOW, `docs/MVP_EXECUTION_PLAN.md`,
  `docs/DEFERRED.md`, and `docs/DEPENDENCIES.md`; then refresh Graphify.
- Standing memory is `~/.claude/projects/<encoded-cwd>/memory/MEMORY.md`.
- Persona-not-found from a bare-root session means use the symlink or inline the persona into
  `general-purpose`.
- Headless Codex `--json` plus `--output-schema` with MCP active is unreliable (#15451);
  builders must remain plain-text.
- Normal Claude-runtime isolation and Hylla PRODUCT agent isolation continue to use
  `--bare -p --settings --mcp-config` (or harness RunDir + lagom pins) and require a live API
  key. Omp can inherit `~/.claude` and `~/.codex` MCP state on first run; seed a clean profile
  first.
- Narrow DL-128 exception: when a Codex parent invokes headless Claude for
  Codex-orchestrated MVP DEVELOPMENT, run `-p` WITHOUT `--bare` so this file and repository
  settings/hooks/skills load. In that mode `AGENTS.md` owns the role: do not spawn
  Workflow/Agent children, and require exact `--tools` without `Agent`, exact
  `--allowedTools`, CLI `--disallowedTools`, `--permission-mode dontAsk`,
  `--strict-mcp-config --mcp-config .mcp.json`, exact `--add-dir`, and durable
  `--output-format stream-json --verbose --include-hook-events`. The Codex orchestrator
  mechanically audits the raw stream outside model context before accepting the result.
