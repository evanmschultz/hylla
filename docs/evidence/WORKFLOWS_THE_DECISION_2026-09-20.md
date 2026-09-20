# Workflows — the decision doc

Read section 1. Answer it. Everything else can wait.

Written 2026-09-20. Every claim about our code was re-checked against the bytes today.

---

## 1. WHAT I THINK YOU WANT

You told me to say your intent back to you before research goes further.

Here it is. Tick each one, or correct it.

**1.** It should work like the Claude Code workflow engine. You write the shape of the run. The engine runs the agents.

**2.** The kanban is the channel. Runs start there. Runs report there. Questions to you arrive there. The record lives there. Not a side channel.

**3.** It fails before it runs. A broken workflow is refused up front, and told where. Never discovered halfway through a chain.

**4.** Strongly typed, over raw JavaScript. What you actually want is errors caught early — not one particular type system.

**5.** The sandbox is an allowlist. Nothing is permitted unless it was declared. A declared step may still do a real thing, like deleting a scratch directory.

**6.** An agent writing a workflow is limited in what ad-hoc code it may add.

**7.** Workflows are built from reusable parts. Referenced by name. Not copy-pasted.

**8.** A workflow can be saved, or run once and thrown away.

**9.** The JSON format stays, unless research finds better.

**10.** The language is open. Rust, Go, JavaScript, Python. Nothing is assumed.

**11.** No compile trash. This is as hard a constraint as type safety. Nothing may quietly fill a disk.

**12.** The engine can fire non-agent steps by itself, when a declared state is reached.

**13.** A step may call another harness. Hylla still keeps the record, cleans up, and shows it.

**14.** Definitions should eventually be shareable. Publishable, installable, reusable.

**15.** Still open, in your own words: does the workflow layer need its own type safety at all, when the binary underneath is already Rust?

---

## 2. WHAT WE ALREADY HAVE

This is the surprise, and it changes how big the job is.

You have been told for weeks that this was unbuilt. Most of it is built.

**Events are already an open registry.**
A name exists because a row in the settings database declares it.
Not a compiled list.
`crates/hylla-workflow/src/event.rs:5-11`

**Every activation already records what caused it.**
Each event carries the id of the event that caused it.
The database refuses a cause that was never logged.
`crates/hylla-workflow/src/engine.rs:887`

**Completed steps already cache and replay.**
A finished step writes its result to disk and is not re-run on resume.
`crates/hylla-workflow/src/engine.rs:189`

**Judge and fusion are already definitions, not built-ins.**
Neither is a hard-coded step kind. Both are JSON files lowered before the engine sees the graph.
`crates/hylla-workflow/src/def.rs:393` and `:478`

**An unauthorised run cannot be expressed.**
Not "is rejected" — cannot be written down.
Two tests lock this by failing to compile if it ever becomes possible.
`crates/hylla-workflow/src/engine.rs:500`, `:516`, `:533`, `:574`

**Human gates are real and durable.**
Recipient, timeout, and what to do on expiry are all required.
Leave one out and the workflow is refused by name.
`crates/hylla-workflow/src/def.rs:80-105`, `crates/hylla-workflow/src/validate.rs:445-514`

**A bad definition is refused before it is saved.**
Eighteen typed error codes. Each carries the path to the offending spot.
`crates/hylla-workflow/src/validate.rs:26-100`

**The JavaScript sandbox is real.**
No filesystem. No network. No clock. No random number generator.
Only two functions are injected: read an input, write a log line.
`crates/hylla-workflow/src/hooks.rs:19-27`, `:231-239`

**The kanban exists in two layers.**
An in-memory board, and a durable record in the work database.
Which column a card lands in is read from the declaration, never a compiled table.

### What this means

The foundations you were told to build are built.
The work left is smaller than the notes said, and it is a different shape.

---

## 3. THE HONEST GAP

Two kinds. They need different work.

### Missing entirely

**No subscriber.** Nothing turns an event into an action. The engine cannot auto-fire anything. Your point 12 is unbuilt.

**No non-agent step.** There is no way to declare "run this command". Five step kinds exist, all agent-or-container.

**No timer.** A gate's declared timeout only fires if something re-drives the run — and nothing does. I searched for a timer across the runtime, CLI and web API. Zero.

**Retry is run-wide, not per-step.** It is a config value for the whole run, not data on the step. When retries run out, there is nowhere declared to route to. `crates/hylla-workflow/src/engine.rs:126`

**Inline JavaScript is never checked before the run.** The validator does not parse it. It first compiles mid-run, at `crates/hylla-workflow/src/engine.rs:1503`. **This is exactly the failure you described wanting gone.**

**No one-off run.** Every run loads a saved definition by id. There is no path for a throwaway. Your point 8 is half-built.

**No version, author, or dependency field.** A definition has exactly an id, a name, a format version, and a graph. Nothing is shareable yet. Your point 14 is unstarted.

### Exists, but nothing calls it

This is dead weight that reads as working.

**Fusion.** 2,248 lines compiled. Zero production callers.

**The failure-taxonomy auditor.** 2,686 lines compiled. Zero production callers. Its fourteen failure kinds are also a compiled list, which the rules say must be user-replaceable.

**User-written reusable parts.** You can save one to the database. Nothing ever loads it. Every path in production loads the two compiled-in files instead. Verified: four call sites, all `CompositeLibrary::shipped()`.

**Your waiting queue.** A function to list what is waiting on you exists in the database layer. Zero callers. Nothing shows you your queue.

**Six kanban columns are unreachable**, because nothing emits the events that would move a card into them.

---

## 4. THE REAL CHOICES

### Choice A — the language, and how a workflow is checked before it runs

**The thing worth knowing first.**

The engine you named as the model is **untyped plain JavaScript**.
Its own docs say so: type annotations, interfaces and generics fail to parse.
Its fail-before-run is a **parse check**, not a type check.

So your complaint was never that the language was untyped.
Your complaint was that **the failure arrived late**.
Those are different problems with very different price tags.

| Option | Buys | Costs |
|---|---|---|
| **1. Keep JSON + JavaScript. Add a parse gate before the run.** | Closes the actual complaint. Days, not months. | Still untyped. A typo in a variable name still fails live. |
| **2. Our own small typed language** | Total checking. Nothing ambient exists to sandbox. | You own a language forever. |
| **3. Borrow Starlark** (Meta's, a Python subset) | Hermetic by design — no filesystem, network or clock. Safe for untrusted code. | Still dynamically typed. New syntax to learn. |
| **4. Expressions only (CEL)** | Guaranteed to terminate. Fully checked. Very fast. | Cannot express a general step. Only fits if the graph stays declarative. |
| **5. TypeScript checked ahead, run as JavaScript** | Real types. Node strips them with no build output. | The runtime never checks anything. And the sandbox is now the JavaScript host's problem. |
| **6. WASM components** | Strongest typing and strongest composition in the survey. | Build artefacts. See section 5. |

**My recommendation: option 1 now, and decide 2–4 later with real usage in hand.**

One sentence why: the failure you described is one missing check, not a missing language — and adding that check tells us within a week whether anything else is actually wrong.

**What option 1 concretely means.** Before a definition is saved, and again before a run starts: parse every inline script; refuse the whole workflow with the line and column if any fails. That is what the engine you admire does, and it is the property you liked.

---

### Choice B — where the sandbox boundary actually sits

Four levels. Only some are real boundaries.

**The distinction that matters.**

*Refusing by name* — a gate compares a string to a list and says no. The capability still exists in the process. Any spelling the list did not anticipate gets through. **We have measured this failing twice in our own repo.**

*Removing the capability* — the function is not there. There is no spelling that reaches an absent function.

| Level | Genuinely enforces | Only looks like enforcement |
|---|---|---|
| **1. A list of allowed command names** | Keeps unused tools out of an agent's context. Real, and worth having. | Not a security boundary. Aliases and glued characters walk past it. |
| **2. A language with no I/O** (what we ship) | Absolute for ambient access. The function does not exist. Plus memory, stack, operation and time caps. | Does not confine what an injected host operation does. Inject "run a command" and the sandbox ends there. |
| **3. Capability handles** (WASM) | The module holds a handle to exactly the directory you gave it, and cannot name another. | Requires compiling the whole step to WASM. A native subprocess escapes entirely. |
| **4. OS-level sandbox** (macOS Seatbelt, Linux Landlock) | The only level that survives spawning a process. Kernel-enforced, inherited by children. | Per-platform, partly deprecated by Apple, with a permanent tail of exceptions. |

**The honest problem for your point 5.**

You want a declared step to be able to delete a scratch directory.
The moment a step spawns a process, **only level 4 still applies**.
Levels 2 and 3 confine the language, not the process.

**My recommendation: level 2 for the language — we already have it — and level 4 for any command step, with the step refusing to run when the OS sandbox is unavailable.**

One sentence why: anything less means "delete a scratch directory" is enforced by a string match, and we have already measured string matches being walked past in this repo.

**Worth stealing regardless of level.** The Claude Code engine refuses the spawn whenever a narrowing cannot be made to bind — "refusing the spawn rather than running it un-narrowed". That is fail-loud at the exact irreversible moment, and it costs us nothing to copy.

---

### Choice C — what a reusable module is, and what to call it

You asked for prior art before inventing a term. Here is what exists.

| System | Their word |
|---|---|
| GitHub Actions | composite action (steps) / reusable workflow (whole job) |
| Argo | WorkflowTemplate |
| Tekton | Task / Pipeline, shipped as a bundle |
| Dagger | module, made of functions |
| Terraform | module |
| Ansible | role / collection |
| Home Assistant | **blueprint** — "a fill-in-the-blanks version of an automation" |
| Windmill | script, composed into flows |
| WASM | component / world / interface |
| **Hylla today** | **composite** |

**Three things every one of them does.**

1. Two sizes coexist — a **step-sized** unit, and a **whole-workflow-sized** unit. GitHub's split is clearest: composite actions replace repeated steps, reusable workflows replace whole jobs.
2. Parameters are **named inputs**. Nothing fancier.
3. **Nesting is bounded or banned.** Claude Code: one level, deeper throws. Hylla: single-pass, a reusable part cannot contain another. Two systems reached the same answer independently.

**My recommendation: keep the word "composite" for now, and add the second size later if you want it.**

One sentence why: nothing in the survey is a better word, and inventing one before the thing is used would be naming a shape we have not felt yet.

**The real work here is not the word.** It is that a user-written one is saved to the database and **never loaded**. That is a wire, not a design.

---

### Choice D — does the JSON definition survive?

**My recommendation: yes. Extend it, do not replace it.**

One sentence why: it already round-trips byte-stable, rejects unknown fields, publishes a schema, and refuses eighteen classes of error by path — replacing it would rebuild all of that to get the same answer.

**What it would need added, each one a small piece of work:**

- A non-agent command step (your point 12).
- Per-step retry, and where to go when it runs out.
- A version, an author, and dependencies (your point 14).
- A way to run one without saving it (your point 8).
- Hook limits declarable, instead of five compiled constants.
- The failure taxonomy as a definition, not a compiled list of fourteen.

**What it genuinely cannot express today**, and is a design question, not a wiring one:

- Fan-out over a collection. `parallel` is a fixed set of steps, not a map over data.
- A reduce step.
- Any event subscription at all.

---

### Choice E — how the kanban drives it

Today it works in **one direction only**.

Works: a run asks you a question, a card appears, you answer the card, the run resumes.

Missing:
- You cannot start a run from a card.
- You cannot see what is waiting on you. The database function exists with no caller.
- Six columns exist that nothing can ever reach.

| Option | Buys | Costs |
|---|---|---|
| **1. Wire the queue view and card-starts-run** | Your point 2 becomes true. Small, well-understood work. | The kanban is a view, not the driver. |
| **2. Make the card the run's identity** — the run *is* the card | Fully your point 2. One record, one place. | Larger. Touches the durable projection. |
| **3. Kanban as a subscriber** — a card entering a column fires a workflow | Gives you point 12 through the board itself | Needs the subscriber that does not exist yet. |

**My recommendation: option 1 now, and option 3 as the shape the subscriber should take when it is built.**

One sentence why: option 1 is days of wiring against things that already exist, and it will show us whether option 2's bigger move is actually wanted.

---

### Choice F — does the workflow layer need its own type safety at all?

Your own open question. Here is the honest answer.

**Type safety and fail-before-run are separate things.**

- TypeScript is fully typed, and its runtime checks nothing.
- CUE and CEL are weakly typed in the academic sense, and check everything before the run.
- The Claude Code engine has no types at all, and refuses four whole classes of mistake up front.

**So: what do you lose today from having no types in the workflow layer?**

Almost nothing, because the graph is already validated hard.
Step ids are checked. Edges are checked. Selectors are checked. Cycles are refused. Gates are checked field by field.

**What you lose is inside the inline JavaScript only.** And you do not need a type system to fix that — you need a parse gate, which is Choice A option 1.

**My recommendation: no separate type system at the workflow layer. Add the parse gate, and let the Rust validator keep doing the checking it already does well.**

One sentence why: everything the validator checks is already typed on the Rust side, and the one unchecked corner is closed by parsing, not by typing.

---

## 5. THE NO-COMPILE-TRASH TEST

You said this is first-class. Here is each option scored honestly.

| Option | Where artefacts land | How big | Grows without bound? |
|---|---|---|---|
| **Keep JSON + JavaScript** (today) | Nowhere. The engine is built and dropped inside each call. | Zero | **No** |
| **Our own typed language** | Nowhere. | Zero | **No** |
| **Starlark** | Nowhere. | Zero | **No** |
| **CEL** | Nowhere. | Zero | **No** |
| **CUE / Dhall / Pkl** | Nowhere. | Zero | **No** |
| **Rhai** | Nowhere. | Zero | **No** |
| **TypeScript, stripped at load** | Nothing from stripping. A build-info file only if incremental mode is turned on. | Near zero | **No**, if incremental stays off |
| **WASM, Rust-authored** | The component binary, plus an opt-in cache. | Small binary. Cache soft limit 512 MiB, cleaned hourly. | **Bounded**, but the limit is soft |
| **WASM, JavaScript-authored** | The component binary **embeds a whole JavaScript engine**. | **About 8 MB per component** | Grows with every module you write |

**Verdict.**

Every interpreted option passes this test for free. It is not a tie-breaker between them.

The constraint only bites on WASM. And the JavaScript-authored WASM option **fails it outright** — 8 MB per module, every module.

**For contrast, the failure mode you lived through:** Dagger's cache targets 75% of the whole disk. Nothing in this survey is in that class. WASM's 512 MiB soft limit with hourly cleanup is a different order of problem.

**One thing to watch that is not in this table.** Our own build directory already reached 266 GB, and our own notes say a Cargo build tree has no garbage collection at all. That is not a workflow-engine problem. But if a future workflow step ever shells out to `cargo`, it becomes one.

---

## 6. WHAT I CANNOT ANSWER WITHOUT YOU

Each of these is a real fork. I have a view on some and none on others. I am not deciding any of them.

**Q1. Which shape is the command step?**
A sixth step kind in the graph? Or a declared harness that happens to be a shell?
Our own constitution names this as an open fork and does not pick.
I lean sixth step kind — a command is not an agent and pretending otherwise will leak.

**Q2. If a command step exists, is an OS sandbox required or optional?**
Required means no command steps on a platform where we have not built it.
Optional means the allowlist is a string match on that platform, which we have measured failing.
I have no recommendation. This is a product call.

**Q3. What may an agent-authored workflow contain?**
Options: no inline code at all — only references to pre-approved parts. Or inline code from a restricted set. Or the same as a human, with a review gate.
No system in the survey treats "written by an agent" as a distinct trust level. We would be first.

**Q4. Does a saved workflow have running instances when you edit it?**
If yes, you inherit Temporal's whole versioning problem — a change mid-flight breaks replay.
If no, editing is simple and a running workflow is frozen at its start.
Today we freeze the definition at run start. That is a defensible answer already; confirm it is the one you want.

**Q5. Do you want fusion alive, or deleted?**
There are 2,248 lines of it with zero callers, and 2,686 more in the auditor.
Wiring them is real work. Deleting them is a decision, not a cleanup.
I will not touch either without you saying which.

**Q6. Shareable — how far?**
A file you copy? A git reference? A registry?
Integrity is solvable. Nobody in the survey has solved "an installed definition declares what it may do, and the host enforces it". That is the same allowlist question arriving from a stranger.

**Q7. Is the kanban the view, or the identity?**
Choice E option 1 versus option 2. This one is genuinely yours.

---

## 7. WHAT NOBODY CHECKED

I am carrying the surveys' own limits through, rather than presenting a clean picture built on partial reading.

**About our own code**

- Nothing was executed. Every "this is built" above is read from the bytes, not from a green test run.
- We did not establish whether any production path re-drives a suspended run under its existing id. I found no such entry point. That is what a gate timeout would need to fire.
- One MCP file (the card tools, 24 KB) was not read to the end. Card-starts-a-run may exist there; I did not find it, and I did not prove its absence.

**About the Claude Code engine**

- Its resume is same-session only. It does not survive the process. That is the largest gap between it and what you asked for, and nobody has shipped the thing you actually need.
- There is a second-generation engine compiled into the binary and switched off — facts, subscriptions, a durable journal with a cause edge. Very close to what you described. **And even that one loses its rules and in-flight work on restart.**
- Token and tool-call totals in its run records read as zero in this build. They are unpopulated, not measured. Do not trust them.

**About the language survey**

- Whether Steel is statically typed — its README and a secondary source disagree. Unresolved.
- Gluon's maintenance status and sandbox properties — not verified.
- The Rust CEL implementation's maturity — not verified.
- Whether several JavaScript-authored WASM components can share one engine, which is what would collapse the 8 MB-per-module cost — not established.
- TypeScript 7's release date — reported, not verified.

**About anything in this document**

- Where I wrote UNKNOWN, I mean it. I did not fill a gap with a plausible sentence.

---

## SOURCES

Three surveys, all done today, all read before this was written.

1. Our engine — what exists, what is ruled and unbuilt, where we compile in what a user should declare.
2. The Claude Code dynamic engine — derived from the shipped binary, the loaded skill text, 100 run records and 109 journals.
3. Language and sandbox options — `docs/evidence/WORKFLOW_LANG_SANDBOX_SURVEY_2026-09-20.md`.

Every file and line number in section 2 and section 3 was re-derived against the working tree today.
