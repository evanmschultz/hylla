# An open letter to Anthropic: small gaps that cost a lot

We build Hylla with Claude Code every day, and we like it. This letter lists a few small gaps we hit
while running many agents in parallel. Each is small on its own. Together, they shape a large share
of how Hylla is built, because we work around them.

**You don't need Hylla to benefit from these fixes.** Anyone running parallel agents hits the same
gaps. We'd much rather they were closed at the source than kept in our code.

Everything below is something we measured. Nothing is guessed.

## 1. A message to the orchestrator leaks into the workers

**What happens:** while a Claude Code workflow is starting agents, a message the user sends to the
main session is passed to each newly started agent — and it outranks the agent's own task.

**Measured (2026-09-26):** three workflow launches in a row, each briefed to fix one screen. Twice,
both the builder and the reviewer dropped their task and answered the user's unrelated question
instead. A brief that said "ignore relayed messages" did not stop it.

**Why it matters:** the pattern "one human talks to one orchestrator, which runs many workers" breaks.
The human has to stay silent while work fans out.

**Ask:** deliver a user's message only to the session it was sent to. Let a workflow opt in, by name,
if its workers should receive it.

## 2. There is no "start with nothing" mode that keeps your login

**What happens:** `--bare` switches most things off, but it also stops reading the user's
subscription login. To get a quiet agent that still uses the subscription, we stack many separate
flags, settings keys and environment variables — and a few features can **only** be switched off
by an environment variable.

**Why it matters:** every new Claude Code feature that is on by default quietly lands in every
agent we spawn, until we notice and add another switch. Our defaults always lag.

**Ask:** a single "everything off" mode that keeps subscription login, where the caller then adds
back only what it needs.

## 3. `--setting-sources ""` works, but isn't documented

**What happens:** passing an empty value skips every settings file, which is exactly what an
isolated agent needs. The documented values don't include the empty form, so we rely on behaviour
we can't cite.

**Ask:** document it, or add an explicit `none`.

## 4. Permission rules match how a command starts

**Measured (2026-09-25):** a deny rule for `git clean -f` did not stop `git -C <path> clean -f`,
because the rule matches the start of the command text.

**Why it matters:** a rule meant as a guard is easy to step around by accident.

**Ask:** match on the parsed program and subcommand, not the raw text prefix.

## 5. Instructions injected into sessions, with a fragile opt-out

**What happens:** in some permission modes, Claude Code injects guidance telling the agent to read
and write files with shell commands. That conflicts with rules that require the audited Read, Edit
and Write tools. The only way off is the environment variable `CLAUDE_CODE_THRIFTY_SONIC=0`, and any
other value silently leaves it on.

**Ask:** make it a documented setting, and fail loudly on a value it doesn't understand.

## What these gaps cost us

To stay safe and predictable despite them, Hylla:

- gives every spawned agent its own run folder and its own copy of settings;
- runs every agent's tool access through our own proxy (lagom), so an agent sees only the tools its
  job needs;
- builds parallel work in separate git worktrees, with duplicated build folders;
- and sometimes duplicates whole files and folders, just to keep one agent's context from leaking
  into another's.

Some of that is good design anyway. A lot of it exists only because of the gaps above.

Thank you for Claude Code. We hope this helps.
