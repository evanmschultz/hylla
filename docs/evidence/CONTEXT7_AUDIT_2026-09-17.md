# Context7 audit — can every agent reach it, and does it use it? (2026-09-17)

Read-only audit, landed from its hand-back. **Verdict: the policy does not hold.** Context7 is
available only in the interactive session and in built-in Agent-tool subagents whose persona lists
it. Every headless cascade agent (all `supervise.py` Claude runs and all `codex exec` runs) cannot
reach it at all. Nothing requires its use. Where agents have it, about 1% of runs use it.

## Availability by route

- **Interactive session: can.** Plugin enabled at project scope (`main/.claude/settings.json`
  `"context7@claude-plugins-official": true`, and the bare-root settings); tools allowed by
  `mcp__plugin_context7_context7__*` in user settings; connected this session.
- **Built-in subagents: depends on persona.** 11 of 13 personas list the Context7 tools; `cas_audit`
  and `cas_retro` do not. `general-purpose`, `Explore`, `claude` and forks inherit all tools.
- **Headless `supervise.py` agents: cannot.** Three independent blocks: `seed_rundir` writes an
  `mcp.json` with only graphify and `claude_argv` passes `--strict-mcp-config`; the permission allow
  list names no Context7 tools; and the RunDir cwd loads no project settings, where the plugin is
  enabled. 489 result captures, 0 mention Context7.
- **`codex exec` (Sol lenses and builders): cannot.** `--ignore-user-config --strict-config` drops
  user config, which has no Context7 anyway, and no `-c mcp_servers.context7...` is passed. Across
  343 captures: 0 MCP tool calls of any kind, graphify included; 18,537 command executions.
- **Workflows:** disabled; historically 84 audited runs, 0 Context7 calls.

## Policy text

Nothing requires it. HYLLA.md §8 says only "Reference lookups (Context7/docs.rs) before unfamiliar
APIs and after any failure" — advisory, no evidence requirement, no route named. CLAUDE.md, the
cascade methodology and the cascade skill have zero mentions. `brief.py` STANDING carries no
documentation-lookup rule, so no dispatched brief tells an agent to use it. Four personas mention it
in their body text (rs_build, fe_build, and both falsification lenses).

## Actual use

Built-in subagent digests (4,275, 2026-07-10 to 2026-09-17): 54 runs (1.3%) made any Context7 call,
81 calls in total; zero for cas_research (0/130 despite having the tool), cas_probe, cas_fe_plan,
closeout, audit and retro. Libraries looked up: pnpm, reqwest, thiserror, Tauri and a handful of
others once each. **libsql: never.**

**Cascade 62 (libsql vector index):** planner, both plan lenses in both rounds, the probe and the audit
all ran headless and structurally could not use Context7; none of its 37 records cites documentation.
Its executed evidence was strong (the probe read the bundled libsql source and ran against the pinned
build), but the "about 3*sqrt(dim)" default in the root objective has no cited source.

## Changes needed

1. `supervise.py` `seed_rundir`: add a Context7 server to the generated `mcp.json`, add its tools to
   every persona's allow list (prefix `mcp__context7__` under `--mcp-config`), keep
   `--strict-mcp-config` declaring both servers.
2. `run_sol.sh`: declare Context7 (and graphify, which codex runs also cannot reach) via `-c`, tested
   against `--strict-config`.
3. Add the Context7 tools to the `cas_audit` and `cas_retro` personas.
4. `brief.py` STANDING: a hard DOCS-AS-EVIDENCE rule beside GRAPHIFY-FIRST, reaching every supervised
   role.
5. HYLLA.md §8/§7/§5: make the lookup a MUST naming every route and the evidence requirement.
6. Add a Context7 call count to agent audit digests beside graphify-first.
7. Verify with one headless supervised dispatch and one Codex run that each make a real `query-docs`
   call, confirmed from the capture's tool stream.
