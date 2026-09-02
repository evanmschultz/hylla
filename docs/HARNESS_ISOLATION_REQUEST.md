# A request to harness authors: make per-agent isolation a first-class feature

**Status: DRAFT, unpublished.** Nothing here has left this machine. Publishing is the developer's
call, not the orchestrator's.

## What we are asking for

We would like CLI coding harnesses — Claude Code, Codex, omp, and the ones not written yet — to
expose a supported way to launch a sub-agent with its own configuration: its own settings file, its
own instruction file, its own MCP server set, its own tool permissions. Declared per launch, by the
caller, without the sub-agent inheriting the operator's project configuration.

Today, as far as we have been able to determine, none of them do.

## Why we need it

Hylla orchestrates agents. When it launches one, that agent must receive exactly the authority the
user declared for it — a pinned branch, a pinned snapshot, a specific tool set — and nothing else.
An agent that inherits the operator's project configuration inherits the operator's authority, which
makes the declaration unenforceable.

There is a second, quieter reason. Keeping a tool out of an agent's advertised set keeps it out of
that agent's context window. A harness that merely refuses a denied tool at an approval gate still
paid for its schema. For an orchestrator running many agents, that cost is not incidental.

## What we do instead, and why we would rather not

Every agent Hylla launches gets a short-lived temporary directory containing its own settings file,
its own instruction file, and its own MCP configuration. The harness is invoked with that directory
as its working root, so it discovers our configuration rather than the project's.

It works. We rely on it, and it is the required default in our own specification.

**But it is a workaround built on discovery behaviour, not on a supported interface.** It depends on
where a given harness looks for configuration and in what order — behaviour that is documented
unevenly, differs between harnesses, and can change in a patch release without anyone considering it
a breaking change. Each harness needs its own translation of the same declaration. When one changes
how it resolves configuration, our isolation degrades, and the failure is silent: the agent still
runs, just with more authority than was declared.

A supported flag would replace all of that with something a harness author has agreed to keep
working.

## What would be sufficient

Anything that lets a caller say *this invocation uses this configuration and no other*. A flag
naming a settings file. An environment variable pinning a configuration root. A documented,
supported guarantee about discovery order that we can rely on across releases. We do not need a
particular shape — we need a contract rather than an inference.

## What we are not claiming

We are not claiming a security boundary. Real filesystem confinement requires OS-level sandboxing;
a working directory supplies a working directory. We are not claiming our approach is the right one
for anyone else, and we are not asking anyone to adopt our model. We are also not claiming to have
surveyed every harness — we have worked against the ones we use, and we would be glad to be told
that a supported mechanism already exists somewhere and we missed it.

## Reproducing the problem

The isolation requirement and its rationale are in `HYLLA.md` §1, under *harness runner + universal
agent isolation*. The measured distinction between removing a tool from an advertised set and
refusing it at an approval gate is recorded in `docs/MVP_DECISIONS_LOG.md` under DL-197.
