# GDD on a copy — the plan

Derived from bytes at `42d235fb`. Every `file:line` below was re-derived this session.
No code was written. This is a plan.

---

## READ THIS FIRST

**Do unit 1 now: make ingest REFUSE when GDD working rows exist.**

Today ingest DELETES them.
That is live data loss, on the shipped path, with no flag to stop it.
It is small, it is required by the ruling whatever else happens, and it does not wait on the copy model.

The rest of the plan is 15 units.
Five of them can start immediately and in parallel.
The copy model itself is blocked on one question only you can answer (OQ1: may GDD shell out to `git`?).

Three things are worse than expected and are called out below:

1. The snapshot clock has **no safe allocator** for more than one writer on a branch.
   The thing that makes today safe is the working-band counter — which the ruling deletes.
2. A markdown edit **silently deletes every section node inside it**, today, as a normal success.
3. The false docstring's real cause is **in bage, not here**, so the fix lands in bage first.

---

## 1. TODAY versus REQUIRED

### Where the edit lands

| | Today | Required |
|---|---|---|
| Files | The live checkout the caller named. | A copy in a temp dir. |
| Graph | The live branch. | A new branch holding a copy of the graph. |
| Git | No branch is made. | A worktree on a matching branch. |
| Who sees it | Everyone. | Only the agents on that copy. |

Today's edit writes bytes at the path ingest recorded: `crates/hylla-gdd/src/coordinator.rs:177-217`.
Nothing in `crates/` creates a branch or a worktree. `crates/hylla-ingest/src/git.rs:185` only OPENS one.

### How a version is recorded

Today the first edit of a session closes the committed row and inserts one working row.
`crates/hylla-storage-libsql/src/advance.rs:772-786`.

Every edit after that is a bare `UPDATE` on the same row.
`crates/hylla-storage-libsql/src/advance.rs:815`.
So a session keeps no per-edit history at all.

Required: an ordinary close-and-insert on the copy branch, every time.
That is the normal versioned clock. No scaled numbers, no in-place update.

### How the number is encoded

Today: `N * 1_000_000 + seq`. `crates/hylla-model/src/snapshot.rs:50`.
Working rows are hidden from committed reads by a modulo test.
`crates/hylla-storage-libsql/src/reads.rs` — `push_exclude_working_band`.

Required: plain committed ordinals on the copy branch. The projection goes away.

### How work is published

Today: a promotion step re-stamps working rows into the next committed band, in one transaction.
`crates/hylla-storage-libsql/src/promote.rs:91`.
Git commit runs first, inside `hylla_gdd_commit`.

Required: git MERGES the copy branch into the live branch, files first.
Merge fails loud on conflict.
Then ingest of the merged commit updates the live graph.
There is no promotion step.

### How a session knows which files it touched

Today: it does not know. It re-derives the set from row bands.
`crates/hylla-mcp/src/tools/gdd.rs:4966` onward.
The session table carries no file set: `crates/hylla-settings/src/migrate.rs:290`.

Required: the copy IS the session. Its file set is the manifest captured when it was made.

### What happens to a summary

Today: re-ingest writes `enrichment: None` everywhere.
`crates/hylla-ingest/src/builder/code.rs:701,718,745,766,1059,1156`, `builder/doc.rs:355,372,395`.
So re-ingest destroys every summary.

Required: carry the summary over by path id plus content hash, but ONLY where
neither the node nor anything it depends on changed.
A dependant of a changed node re-summarises.

Nothing implements either half.
`review_due` is stored (`crates/hylla-storage-libsql/src/schema.rs:86`)
but hardcoded `false` by both writers
(`crates/hylla-fe-api/src/api.rs:1376`, `crates/hylla-enrich/src/ready.rs:321`)
and the column is not indexed.

### What ingest does to an open session

Today it DELETES the session's rows, unconditionally, before doing any work.
`crates/hylla-ingest/src/pipeline.rs:1047-1054`.
The only reaction to a non-clean sweep is a log line: `pipeline.rs:1060`.
The sweep function takes no consent parameter: `crates/hylla-storage-libsql/src/reconcile.rs:214`.

Required: REFUSE. Fail loud, zero mutation, no auto-clean.
Ruled at `docs/MVP_DECISIONS_LOG.md:8050`, still standing at `:13123`.

**Nothing can tell a crashed session from a live one.**
The GDD lock is an in-process lock inside the MCP server (`crates/hylla-mcp/src/tools/gdd.rs:4196-4225`).
A `hylla ingest repo` in another process never takes it.

### Non-code

Today markdown passes every gate and IS given section nodes by ingest
(`crates/hylla-ingest/src/builder/doc.rs:387`).
But the re-ingest fold reads blocks from bage, and bage returns ZERO blocks for markdown —
recorded in our own source at `crates/hylla-ingest/src/builder/doc.rs:7-8`.

With zero blocks, the fold takes the "identity deleted, safe to close" branch:
`crates/hylla-gdd/src/reingest.rs:956`.
The guard written to stop exactly this sits four lines LATER, at `:964`, and is never reached.

**So editing a real markdown document silently closes every section inside the edited span.**
Zero tests cover it.

Required: markdown is first class, and a directory of many markdown files is an ordinary case.

### Grouping

Today: no grouping concept exists anywhere in the GDD path.
Required: what shares a copy is the user's DECLARED grouping.

---

## 2. KEEP and REPLACE, mapped to files

### KEEP — moves into the copy unchanged

| Piece | Where |
|---|---|
| bage integration, anchor-hash parity | `crates/hylla-gdd/src/coordinator.rs:138-142`, `:204`; test `crates/hylla-gdd/tests/anchor_contract_parity.rs` |
| Locator conversion | `crates/hylla-gdd/src/resolve.rs:80-100` |
| Re-ingest range and containment classification | `crates/hylla-gdd/src/reingest.rs:645-722` |
| Typed contained-arm error | `crates/hylla-gdd/src/reingest.rs:177,193,213` |
| Atomic rename ChangeSet | `crates/hylla-gdd/src/rename.rs` |
| Node and edge CAS validation | `crates/hylla-storage-libsql/src/advance.rs:396-420`, `:181` |

### KEEP ON CONDITION — the condition is not met yet

| Piece | Where | The condition |
|---|---|---|
| File-first coordinator with read-back verify | `crates/hylla-gdd/src/coordinator.rs:177-217` | Cleanup and partial-write reporting must be corrected first. |
| `applied_landed_disk` | `crates/hylla-mcp/src/tools/gdd.rs:1122-1137` | Its docstring is false today. See below. |

The false clause, verbatim from `gdd.rs:1126-1128`:

> "A prepare/commit reject (region conflict, drift, WAL fault) rolls the plan back with NO disk change → FALSE."

The contradicting bytes are in bage `v0.9.1`
(`~/.cargo/git/checkouts/bage-745506675195b453/13d7281/src/session.rs`):
the per-file commit loop restores on failure at `:673`,
then `wal::clear` runs at `:679` — **after the loop, outside the restore arm.**

So a WAL-clear failure returns an error with every file already rewritten and nothing restored.
That error is not Conflict, Drift, Exists or NotFound, so it funnels to the generic arm
(`crates/hylla-gdd/src/coordinator.rs:103-113`) and `applied_landed_disk` answers FALSE.

Two real consequences: the trusted-root pin is released while our bytes sit on that root,
and the settle step is told the disk is clean when it is not.

### REPLACE — deleted by the copy model

| Piece | Where |
|---|---|
| Scaled-snapshot edit clock | `crates/hylla-model/src/snapshot.rs:50,86-108` |
| In-place working writes | `crates/hylla-storage-libsql/src/advance.rs:815` |
| Band projection | `crates/hylla-storage-libsql/src/reads.rs` — `push_exclude_working_band` |
| Promotion as publication | `crates/hylla-storage-libsql/src/promote.rs:91` |
| Live restore / reopen / wipe lifecycle | `crates/hylla-storage-libsql/src/reconcile.rs:363-387` |
| Band-keyed session and path inference | `crates/hylla-mcp/src/tools/gdd.rs:4966+`; `crates/hylla-settings/src/migrate.rs:290` |
| Shadow-graph merge | the merge half of `crates/hylla-mcp/src/tools/shadow.rs` |

### KEEP AND EXTRACT

| Piece | Where | Why extract |
|---|---|---|
| Validate-all-before-any-write | `crates/hylla-storage-libsql/src/advance.rs:1299-1350` | It lives inside the working-band writer that is being deleted. |
| CAS validation | `crates/hylla-storage-libsql/src/advance.rs:396-420` | Same. The contract survives; its host does not. |

### PRECEDENT — the copy half of shadow already works

`crates/hylla-mcp/src/tools/shadow.rs:287-404` already copies a graph onto a new branch.
It rewrites the `@<branch>` part of every id (`:147-152`) and lands it in one apply (`:388-395`).

Four gaps to close when it is reused:
- it copies open rows only, so zero history
- it writes no artifact row for the destination branch
- **it copies no embeddings**, so the copy branch cannot be searched
- it drops an edge whose endpoint was skipped, silently (`:372-374`)

---

## 3. THE DECOMPOSITION

Each unit has ONE observable that proves it done.
"Risky" means it needs both QA lenses and an executed probe.

### Start now, in parallel — nothing blocks these

**U1 — Ingest refuses on open working rows. RISKY.**
Observable: ingest against an artifact holding one open working row returns a typed refusal naming
the artifact, the branch, the row count and `hylla_gdd_abandon`; and a row count taken after the
attempt equals the count taken before.
Note: three existing tests assert the deletion as correct and must invert
(`crates/hylla-ingest/src/pipeline.rs:2686-2759`, `:3121-3147`).

**U2a — bage reports what it wrote. RISKY.**
Lands in bage, released, then Hylla bumps. No Hylla-side shim.
Observable: a forced WAL-clear failure after bytes land returns a distinct typed error
carrying the list of files already written.

**U2b — Hylla believes it.** (after U2a)
Observable: that new error makes `applied_landed_disk` return TRUE, the trusted-root pin is
retained, and the docstring no longer claims a WAL fault leaves the disk unchanged.

**U3 — Extract validate-all and CAS out of the working-band writer. RISKY.**
Observable: the extracted validator, given a mixed op set whose last op is invalid, changes zero
rows; and the extracted module contains no reference to the working-band predicate.

**U4 — A safe snapshot allocator. RISKY. This is the hidden blocker.**
Today's allocator is read-then-add-one, outside any transaction:
`crates/hylla-cli/src/cmd/ingest.rs:550-567`.
One writer per artifact is fine. Many agents on one shared copy is not.
Observable: N concurrent writers on one branch produce N distinct, strictly increasing
`version_start` values with zero duplicates, against real libsql.

**U13 — Markdown stops losing its sections. RISKY.**
Observable: an edit spanning three nested section nodes leaves all three open and re-resolved;
a genuinely unmatchable node returns a typed error instead of a silent close.

### Next

**U5 — Gate every node in a batch, not just one. RISKY.** (after U3)
The trait doc already names this hole and its own fix at `crates/hylla-storage/src/traits.rs:1872-1881`:
a structural CAS gates a single node and writes every other node in the batch UNGATED.
Rare with one writer. Normal inside a shared copy.
Observable: a batch whose sibling node was concurrently rewritten returns a drift error naming
that sibling and writes nothing.

**U6 — Mint a copy. RISKY.** (blocked by OQ1)
Observable: the minted workspace's git HEAD branch equals the declared copy branch, its directory
is outside the live checkout, its manifest lists every file with its hash, and the live checkout's
`git status --short` is byte-identical before and after.

**U11 — Dependants get marked stale. RISKY.**
Observable: changing a leaf marks every transitive dependant up to the artifact node, and the
sweep query for stale nodes uses an index.

### Then

**U7 — Copy the graph onto the copy branch. RISKY.** (after U4, U6)
Observable: node count AND embedding count on the copy branch equal the live branch's; every
copied id carries the copy branch; any dropped edge is reported, not skipped.

**U8 — Edits land on the copy. RISKY.** (after U3, U4, U5, U6, U7)
Observable: two sequential edits to one node produce two distinct row versions with distinct
`version_start`; and the edit path contains no reference to the working band.

**U9 — Merge, files first. RISKY.** (after U6)
Observable: a conflicting live edit makes merge return a typed conflict naming the path, with zero
graph mutation; and a non-code original changed since the copy returns a typed drift naming it.

**U10 — Ingest the merged commit, carrying summaries. RISKY.** (after U9, U11)
Observable: after merging a change to A where B depends on A, both A and B carry no summary and
are owed one; an untouched C that depends on nothing changed keeps its exact prior summary bytes.

### Finish

**U14 — Declared copy retention.** Not risky. (after U6)
Observable: an undeclared retention key makes cleanup refuse, naming the key; a declared value is
honoured and what was reaped is reported.

**U15 — Declared grouping.** (after U6)
Observable: two declared paths grouped into one copy produce one workspace holding both; an
undeclared grouping is refused, naming what is missing.

**U12 — Delete the replaced machinery. RISKY.** (last)
Observable: a search over `crates/` for the scaled clock, the promotion call, the band projection
and the band-keyed path inference returns zero production hits, and the suite is green.

### Ordering, in one picture

```
U1   ─┐
U2a→U2b ─┤
U3 ──┬───┤
U4 ──┤   ├─→ U6 ─┬─→ U7 ─→ U8 ─┐
U13  │   │       ├─→ U9 ───────┼─→ U10 ─→ U12
     └→ U5 ──────┘       U11 ──┘
                          U14, U15 (after U6)
```

---

## 4. THE FIRST UNIT

**U1: make ingest refuse. Your call is right, and the bytes back it.**

Why first:

It is live data loss today. Not a design gap — a running path that destroys work.
`crates/hylla-ingest/src/pipeline.rs:1051` calls the sweep on every ingest.
The sweep deletes every working row for the artifact:
`crates/hylla-storage-libsql/src/reconcile.rs:363-387`.
The only trace left behind is a number in a log line.

It cannot tell a live session from a crashed one, and never could.
The GDD lock is in-process (`crates/hylla-mcp/src/tools/gdd.rs:4196-4225`).
Ingest in another process does not take it.

The damage is worse than "the graph loses some rows".
The graph rows go; the edited bytes stay in the live checkout.
You get a graph that disagrees with git, with no record of what was lost.

It is required whatever happens to the copy model.
`docs/MVP_DECISIONS_LOG.md:8050`, reaffirmed at `:13123`.

It is small. One guard ahead of the sweep, one typed error, and an override that cleans inside the
candidate transaction.

**One honest correction to your framing: it is not purely additive.**

Three existing tests assert the deletion as CORRECT and must be inverted
(`crates/hylla-ingest/src/pipeline.rs:2686-2759`, `:3121-3147`).
That is why it is marked risky rather than trivial.

**And it needs an escape hatch, or a crashed session bricks ingest forever.**
Good news: one already exists. `hylla_gdd_abandon` over MCP
(`crates/hylla-mcp/src/tools/gdd.rs:1839`, storage call at `:4640`).
The refusal message must name it.

There is no `gdd` subcommand on the CLI at all (`crates/hylla-cli/src/cmd/mod.rs`),
so the escape route is MCP-only. That is acceptable for U1, and it is OQ5 below.

---

## 5. OPEN QUESTIONS FOR YOU

Order is mine. Scope is yours. None of these is an orchestrator call.

### OQ1 — May GDD shell out to `git` to make a worktree? BLOCKS U6.

The problem: our git library cannot create one.
Upstream marks worktree create, move, remove and repair as unimplemented.
Everything in `crates/` only reads (`crates/hylla-ingest/src/git.rs:185`).

Options:

- **A. Let GDD run `git worktree add` as a subprocess.**
  GDD is the trusted-repo arm by ruling, where `git status` and LSP are already ruled legitimate.
  Ingest stays subprocess-free, as ruled.
- **B. Contribute worktree creation upstream to gix.**
  Correct, slow, and outside our control.
- **C. Do not use a worktree. Copy the files, like the non-code arm.**
  Then a code copy has no git identity and merge cannot be a git merge — which the ruling requires.

**Recommendation: A.**
The subprocess ban is about ingest and untrusted input. GDD is defined as the trusted arm.
B is worth doing later as an upstream contribution, not as a blocker.
C contradicts "git merges and fails loud".

Note for the record: our own cascade tooling forbids worktrees for QA copies, because
`git worktree add` writes metadata into the real repository.
For GDD that write is wanted — the copy is meant to be a real branch.
The two rules do not conflict; they serve different purposes.

### OQ2 — Does a copy carry history, or only the current state?

Options:

- **A. Open rows only.** Cheap. The copy starts flat.
- **B. Full history.** Time travel works inside the copy. Cost scales with the artifact's age.
- **C. A declared depth.** More machinery.

**Recommendation: A for MVP, with the setting shaped so B can be declared later.**
The shadow copy already does A (`crates/hylla-mcp/src/tools/shadow.rs:335`).
Nobody has asked to time-travel inside a workspace.

### OQ3 — Must a copy carry embeddings?

Embeddings-always is a graph-validity invariant.
The existing copy path writes none, so the copy branch cannot be searched.

Options:

- **A. Copy the embedding rows.** Correct, and cheap: they already exist, no provider call.
- **B. Re-embed on the copy.** Spends tokens for the same vectors.
- **C. Label the copy as search-less.** A working agent cannot search its own workspace.

**Recommendation: A.**
It is a row copy, and it keeps the invariant true on every branch.

### OQ4 — What does the retention setting actually retain?

Options:

- **A. The copy branch's graph rows after merge.**
- **B. The git branch and worktree after merge.**
- **C. Both, under one key.**

**Recommendation: C, one key, with "keep nothing" as the shipped default definition.**
A branch whose work is merged is trash, by your own standing rule.
The key exists so someone who wants the audit trail can declare it.
The setting home already exists: hylla-config has a `[gdd]` section
(`crates/hylla-config/src/git_identity.rs:22-26`).

### OQ5 — Does GDD get a CLI surface?

Today GDD is MCP-only. No `gdd` subcommand exists.
With U1 landed, a user whose session crashed must run an MCP client to recover.

Options:

- **A. No CLI. Recovery stays MCP-only.**
- **B. Add `hylla gdd abandon` and `hylla gdd list` only.** Two narrow read/recover commands.
- **C. Full CLI parity with the MCP surface.** Large, and duplicates a surface.

**Recommendation: B.**
A recovery path that needs the thing that crashed is not a recovery path.
Two commands, no edit surface.

### OQ6 — Is a directory of many markdown files the code arm or the doc arm?

Markdown currently routes to the bage/code arm (`crates/hylla-ingest/src/router.rs:50`),
not the document arm (`:48`).
So "a temp dir of copies for non-code" would not cover markdown as the code is wired today.

Options:

- **A. Markdown is code-arm: it gets a git worktree like code.** Matches the routing today.
- **B. Markdown is doc-arm: a temp dir of copies.** Matches the words of the ruling.
- **C. It depends on whether the directory is inside a git repo.**

**Recommendation: A for markdown inside a git repo, B for markdown that is not.**
The deciding fact is whether git can merge it, not what the file contains.
This needs your word because it is scope, not order.

### OQ7 — The atomic rename ChangeSet is kept, but nothing calls it.

`crates/hylla-gdd/src/rename.rs` has no production caller.
Several other re-ingest entry points are the same.

Options:

- **A. Wire rename into the copy's edit path as part of U8.**
- **B. Leave it unwired and delete it in U12.**
- **C. Keep it unwired as a library for later.**

**Recommendation: A.**
Renaming a file inside a workspace is an ordinary thing to do, and the code exists.
C is how dead code accumulates.

---

## 6. WHAT BREAKS, AND THE MIGRATION

### Who is affected

Nobody outside this machine. GDD ships no CLI and is not released.
The users are our own agents and our own dogfooding.

### What breaks

**Every open GDD session at the moment of the switch.**
Working rows are scaled snapshots. Committed rows are plain ordinals.
After the change, the scaled encoding has no meaning.

**Every tool call that names a band.**
Session identity is inferred from row bands today. Bands go away.

**The promotion tool.**
`hylla_gdd_commit` promotes working rows. After the change, publication is a merge.
The tool name can survive; what it does changes completely.

**Any query that relied on working rows being hidden.**
The band projection disappears. A copy branch is simply another branch, visible like any branch.

**The shadow merge tool.**
It is on the replace list.

**Ingest, once U1 lands and before the copy lands.**
An artifact with stranded working rows stops being ingestable until someone abandons the session.
That is the intended behaviour, and it is why the refusal must name the abandon tool.

### The migration

Ship it in this order and there is no data to migrate.

1. **U1 first.** Stranded rows now refuse instead of vanishing. Nothing is lost while we work.
2. **Before the copy switch, drain.** Every open session either commits or abandons.
   `hylla_gdd_abandon` restores committed HEAD and deletes the working rows.
   This is a one-line operator step, not a migration script.
3. **Decode, do not migrate.** Keep the scaled-snapshot decoder so an old database still opens
   and can be drained. It reads; it never writes.
4. **A row that survives a drain is a refusal, not a repair.**
   If any working row is still present after step 2, the switch refuses and names the artifact.
   Silently reinterpreting a scaled number as an ordinal would corrupt the clock.
5. **Delete the decoder in U12**, once no database in use can contain a working row.

### What we do NOT do

No automatic conversion of working rows into copy branches.
There is no honest way to invent the git side of a copy that was never made.

No silent clean-up. That is the defect we are removing.

---

## UNKNOWNS — stated, not guessed

- Whether `.txt` files behave correctly through the same re-ingest fold as markdown.
  The block shape differs and it was not traced. No probe was run.
- Whether any consumer outside `crates/` and `app/` reads the band encoding.
  The search covered `crates/`; `app/` is workspace-excluded and was not swept for this.
- The measured cost of copying embeddings for a large artifact. Not benchmarked.
- Whether `git worktree add` behaves acceptably on a repository with submodules or LFS.
  Not probed, and it bears on OQ1 option A.
