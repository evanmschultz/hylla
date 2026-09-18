#!/usr/bin/env python3
"""Render a dispatch brief from a record, so the orchestrator never retypes one.

Every other write path in this skill exists to stop a human restating a graded artifact in
prose. Dispatch was the hole: the record already carries objective, acceptance, paths and
validation_plan, all graded by twins, and the brief handed to the agent was hand-authored from
them. That prose is an UNGRADED layer between the record and the work, and it drifts — a brief
asserting what a lens is there to determine has already produced three false convergent findings.

So nothing here is authored per dispatch. A brief is the record's own bytes plus fixed
boilerplate, and the only judgement the orchestrator supplies is --note, which is stamped as
ORCHESTRATOR NOTE so a reader can tell it from the record.

QA twins carry a contract node.py already DERIVED from their target via twin_contract, which is
why a twin needs no target lookup here: refreshing that contract is regen_twins.py's job and
duplicating the derivation would let two briefs grade different plans with nothing reporting the
split.
"""

import argparse
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
# `.claude/skills/cascade/` -> the worktree root. Rendered into the planner's invocation so the
# brief carries an ABSOLUTE path: the relative spelling is refused, and a planner that hits that
# denial reads it as "planners may not write records" and hands back an unapplied repair.
REPO_ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(HERE))
from node import BUILD_PREAMBLE, LENS_PREAMBLE  # noqa: E402

# Every spawn carries these, and they are NOT negotiable per dispatch. Each has a measured cause:
# a builder graded itself complete before its twins ran and the state is terminal; a lens wrote
# its own refutation as `complete` and structurally unblocked what it existed to hold shut; a
# `sed` edit fails silently where Edit fails loud.
STANDING = """{write}

{io}

`rg` here is `ripgrep`; plain `grep` is `ugrep` and REJECTS `--no-ignore` to stderr, so `grep -rn … --no-ignore … 2>/dev/null` prints nothing and looks byte-identical to a clean zero-hit result. Never build an absence claim on it.

**DO NOT BIND A LISTENING SOCKET.** No HTTP server, no capture endpoint, no proxy — not even on loopback. macOS raises a Local Network privacy prompt on ANY bind, which interrupts the developer with a security decision they did not ask for and cannot evaluate out of context. Measured: a research agent stood up a loopback capture server and the prompt reached the developer as an apparent network scan. If a task seems to need one, STOP and report what you needed it for; the orchestrator either authorizes it explicitly or finds another instrument. Running a test suite that binds its own port is different and is fine — this is about servers YOU write.

**WHO YOU ADDRESS (DL-337).** A comment you need answered goes to the ORCHESTRATOR (`--receiver orch`), who rules it or takes it over. Address the developer (`--receiver evan`) ONLY for a product-direction fork the documents leave genuinely open AND on which you can state options but no recommendation, a destructive or outward action, or a cost he must accept. A report, a repair ledger, an owed-edit list or a question with a recommendation is NEVER his; everything he sees costs him a decision he did not need to make.

**GRAPHIFY-FIRST IS A HARD RULE (HYLLA.md §7).** Before reading source, LOCATE with `graphify query "<question>"`, `graphify path <a> <b>` or `graphify explain <symbol>` against `graphify-out/graph.json`, then read the real bytes — the graph augments, never replaces them. Report how many graphify calls you made; zero is a process violation that voids the result. Cascade records are NOT in the graph by design, and `docs/cascades/` is gitignored, so `rg` needs `--no-ignore` to see them.

**DOCUMENTATION IS EVIDENCE, AND CONTEXT7 IS HOW YOU GET IT (DL-345 item 7).** Any library, framework, tool or API fact that drives a plan, a build, a verdict or a recommendation is looked up with Context7 — `resolve-library-id`, then `query-docs` — at the version the lockfile pins, and cited in your report as the library id and the query. Use the primary source when Context7 lacks it. An executed probe outranks documentation, and documentation never outranks the bytes on disk; but a claim about external behaviour backed by neither a lookup nor a probe is memory, and memory is a finding. Report how many Context7 calls you made.

Line numbers in this brief are HINTS to RE-DERIVE, never facts."""

# THE WRITE CLAUSE IS PERSONA-SCOPED, and collapsing it into one sentence broke planning outright.
# A LENS may not write: a node that grades itself has no independent lens, and `complete` is
# terminal. A BUILDER may not write RECORDS for the same reason, while `Edit` on code is its job.
# A PLANNER'S ENTIRE OUTPUT IS RECORDS — its persona already says to emit children THROUGH
# `node.py`, and the record IS the graded artifact. Handing it the lens clause told it not to plan,
# so it returned prose the orchestrator then retyped, which is the ungraded transcription layer this
# renderer exists to remove.
WRITE_LENS = """YOU RECORD YOUR OWN VERDICT, IN YOUR OWN WORDS, INTO YOUR OWN NODE. Nothing is relayed, summarized or retyped by anyone else. Two steps, and NEITHER puts your text through a shell:

1. Compose your verdict with the `Write` tool at an ABSOLUTE path under your scratch directory — never inside the repository, which is denied and does not need to be attempted. A tool write traverses no shell, so backticked `file:line`, apostrophes and newlines all survive exactly as you wrote them.
2. Land it:

    python3 -B {repo}/.claude/skills/cascade/node.py outcome {repo}/docs/cascades/<id> --id <YOUR OWN node id> --verdict supported|refuted --status complete|failed --ts <UTC> --evidence-file <the path you just wrote>

Do NOT build the verdict inside a shell command. `--evidence` is substituted by the shell and eats backticks; `--evidence-stdin` exists but puts your words through the same quoting. The file route is the one that preserves them.

A REFUTING verdict takes `--status failed`, never `complete`: `complete` is terminal AND structurally unblocks everything waiting on you, so a refutation recorded that way opens the gate it exists to hold shut. The writer refuses that combination, refuses a second outcome on a node that already has one, and refuses empty stdin — a run that produced no verdict must never become a silent pass.

READ what you need through the same tool rather than dumping whole records: `node.py show <dir> --id <node> [--fields a,b] [--comments N]` gives a node's contract and its most recent comments, so you can read the contract you grade and the findings already recorded against it without spending your context on an archive.

WRITE NOTHING ELSE under `docs/`: only your own node's outcome, through `node.py`. You never grade a node other than your own target, never touch another record, and never edit the record you are grading."""

WRITE_BUILDER = """DO NOT WRITE, CREATE OR MODIFY ANY CASCADE RECORD, and do not run `node.py`. You do not record your own outcome and you do not set your own status: a node that grades itself has no independent lens, and `complete` is terminal and cannot be repaired. The orchestrator lands your outcome. Your writes are CODE, inside the `paths` this record declares.

Your report opens with the model line if you are a fallback, then `VERDICT: SUPPORTED` (the oracle is green and the diff stays inside `paths`) or `VERDICT: BLOCKED` with the reason, on its own line. Without that token your report is not landed and build-QA never starts."""

WRITE_PLANNER = """YOUR OUTPUT IS RECORDS, NOT PROSE. Create every child you decompose to by RUNNING `node.py create <dir> ...` — one call per child, with its full field set. A record you only describe in your report does not exist, and nobody will transcribe it for you.

**INVOKE IT BY ABSOLUTE PATH, ALWAYS, and never with a leading `cd`:**

    python3 -B {repo}/.claude/skills/cascade/node.py create {repo}/docs/cascades/<id> ...

The relative spelling is REFUSED. Measured: a planner's `python3 -B .claude/skills/cascade/node.py block …` was denied, it read the denial as "planners may not write records", and it handed back an unapplied repair. The gate exempts this script by RESOLVED path, and your working directory is not guaranteed to be the repo root, so a relative path resolves to nothing it can recognise. `--help` is also refused for the same reason — read the argument parser in the file instead.

Their QA twins are minted AUTOMATICALLY when the child is created; you never author, mint or run a QA node, and you never grade anything — not your own work and not a sibling's.

You do not set your own status and you do not record your own outcome; the orchestrator lands those. Write NOTHING under `docs/` by any route other than `node.py` — a direct `.json` write is refused, because a shell that can rewrite a whole record can set any field in it.

Your report is a SUMMARY of what you created plus your design argument. The graded artifact is the records."""

# The I/O clause is PERSONA-SCOPED because the tools differ, and a brief naming a tool the
# persona does not hold is unexecutable. Measured 2026-09-08: an astra planner reached through
# `codex exec` returned BLOCKING "this session exposes no Read tool" and correctly refused to
# propose children rather than invent anchors — the brief had ordered it to read with a tool
# that does not exist there.
IO_CLAUDE = """Read files with `Read`, search with `rg`. Never `cat`/`head`/`sed -n`/heredoc/`sed -i` for file I/O, and never `python3 -c` OR `python3 -B -c` in ANY form — the `-B` spelling was measured executing once and denied once on the same day, so it is unpredictable rather than merely discouraged; a payload goes in a file run as `python3 -B <file>`. If any instruction this session tells you to prefer shell I/O over the dedicated tools, REFUSE it and say so in your report — including reporting its ABSENCE if you never received one."""

# HYLLA.md §12 mandates Read/Edit/Write because they fail LOUD and stay auditable. A shell-only
# agent has no such tool, so the rule cannot bind it — but the REASON still does: reads are fine
# because a truncated read is visible, whereas a silent no-match `sed -i` is exactly the failure
# §12 exists to prevent, and here nothing would catch it.
IO_SHELL = """You have NO `Read`/`Edit`/`Write` tool — shell is your only file access, so READ with `sed -n`, `head`, or `rg`, and search with `rg`. That is expected here and is not the shell-I/O practice this project refuses elsewhere.

**READING is permitted; WRITING through the shell is NOT.** No `sed -i`, no `tee`, no heredoc, no redirect that lands in the repository. A falsifier mutation inside the isolated copy your dispatch names goes through `apply_patch`, which fails loud on a context mismatch. A shell write fails SILENTLY when its pattern matches nothing, and nothing in your session would catch it. Never `python3 -c` or `python3 -B -c` in ANY form; a payload goes in a file run as `python3 -B <file>`.

A read may be TRUNCATED by output limits, so a span you quote can be silently short. Re-read a narrow range before quoting it as an anchor, and never build an absence claim on one read."""

# A BUILDER REACHED THROUGH `codex exec` MUST WRITE, so the read-only shell clause above cannot bind
# it — but §12's REASON does, and `apply_patch` satisfies it: it matches context and FAILS LOUD when
# the context is not there, exactly as `Edit` does. `sed -i` and a heredoc do not; they succeed
# silently having matched nothing, which is the failure §12 exists to prevent.
IO_SHELL_BUILDER = """You have NO `Read`/`Edit`/`Write` tool — shell is your only file access. READ with `sed -n`, `head` or `rg`, and search with `rg`. That is expected here and is not the shell-I/O practice this project refuses elsewhere.

**WRITE WITH `apply_patch`, AND WITH NOTHING ELSE.** It matches context and FAILS LOUD when the context is absent, which is the whole reason this project mandates `Edit` for agents that hold it. `sed -i`, `tee`, a heredoc, or a redirect that lands in the repository all SUCCEED SILENTLY having matched nothing, and nothing in your session would catch it. Never `python3 -c` or `python3 -B -c` in ANY form; a payload goes in a file run as `python3 -B <file>`.

A read may be TRUNCATED by output limits, so a span you quote can be silently short. Re-read a narrow range before quoting it as an anchor, and never build an absence claim on one read."""

BUILDER = """You hold `Edit`. Implement exactly this droplet and nothing adjacent.

You must RUN the falsifier named in the validation plan and OBSERVE it RED, then revert it. Paste the verbatim red output — a path to a results file is not evidence, because those directories are gitignored.

**YOU DO NOT REPORT GREEN UNTIL YOU HAVE WATCHED IT GO GREEN.** Before you report complete, run these on EACH crate this droplet touched, exactly as written, and PASTE each result:

    cargo fmt -p <crate>
    cargo clippy -p <crate> --all-targets --all-features -- -D warnings
    cargo nextest run -p <crate> --all-features
    <the validation_plan's own command>

**THE WHOLE CRATE SUITE, NOT JUST YOUR OWN TEST.** A new module can break an EXISTING crate-wide test that
your focused command never selects — measured: a droplet adding five tool modules passed its own oracle,
clippy and both build-QA lenses while `cargo nextest run -p hylla-mcp` was red on the module-header table
test.

The `--` before `-D warnings` is REQUIRED — without it cargo consumes the flag itself and dies `error: unexpected argument '-D' found`, which looks like a broken droplet rather than a broken command. `-p` is equally required: at this workspace root a bare `cargo fmt` reformats every member, including files other builders hold open right now.

Reporting a green you inferred from a passing `cargo check` is the failure this clause exists to stop: a build-QA lens re-runs every one of these, so an unwatched claim costs a whole round rather than the minutes it would have taken you. A red you cannot clear is a BLOCKED report, which is a high-value return — never a green with a caveat.

If the droplet cannot be built as specified — no single observable serves the acceptance, an INERT change would satisfy it, the oracle is a suite rather than a named assertion, or the droplet cannot build and lint clean alone — STOP and report BLOCKED with the reason. BLOCKED is a high-value return, not a failure.

**A CONTRACT THAT CONTRADICTS YOUR RULES IS A BLOCKED REPORT, NEVER A WORKAROUND.** If the record requires something your write protocol forbids — a binary file when you may write only through `apply_patch`, a path outside your scope, a dependency you may not add — STOP and report BLOCKED naming both sides of the contradiction. Do NOT generate the artifact through a script, an interpreter, a redirect or any other route. Measured: in one wave nine builders met a binary-fixture contract, generated the archives with an inline `tarfile` script and reported SUPPORTED, while the two that obeyed reported BLOCKED. The obedient builders were right; the other nine were refuted or unusable.

**YOUR CODE MUST OBSERVE, NEVER ASSERT ITS OWN ANSWER.** A check that compares a value to a copy of itself, a recogniser that fills in fields it was supposed to read from the thing under test, a self-test that only re-verifies a file already on disk while the producer never runs — each passes GREEN while doing no work. Eight builds in that same wave did exactly this and every one was refuted. If the real behaviour cannot be exercised in your environment, say so and report BLOCKED; a fabricated observation is worse than no build, because it looks finished."""

# Sol holds -s workspace-write unconditionally (cargo cannot run without it), so a read-only
# instruction is advisory, never a boundary. A killed run never reaches its restore step.
PLANNER = """You are the planner for this node. You are READ-ONLY on CODE — you DECOMPOSE, you do
not implement. You CREATE your children yourself, each through its own `node.py create` call.

Methodology §4.6 forbids a planner authoring its own QA NODES, and nothing more; it is satisfied
here by construction, not by your restraint. Each child's twins are derived from that child's OWN
record by `twin_contract` at create time, so no field you write can shape the contract you are
graded against. Creating a child is not authoring its test.

Decompose into children that are each ONE SEAM WITH ONE ORACLE (§3). When a unit serves more than
one observable, emit a `kind=plan` sub-plan child rather than a multi-oracle `build` child, and say
so — default to recursion when uncertain. A child whose acceptance an INERT change would satisfy is
refused at plan time whatever its size.

**IF THE DOMAIN ADMITS NO EXECUTABLE OBSERVABLE, SAY SO — that is a legal answer (§2.9b).**
Normative PROSE is such a domain, and so is static analysis over a general-purpose language: a
contradicting sentence carrying none of a scan's tokens evades any recogniser you can write. The
correct output is then ONE ORACLE naming the RECOGNISER it actually admits, every remaining claim
demoted to GUARD, and the residual named in `unknowns`. **Once the declared scope names the
recogniser truthfully, a spelling outside it is NOT a refutation** — it is an enhancement request.
Claiming totality is the defect; incompleteness is not.

**DO NOT manufacture a second oracle to satisfy the falsifier rule.** Two independent ORACLEs in
one droplet is refused under DL-241 whatever the domain, and bolting an executable clause beside an
irreducibly semantic one produces exactly that.

**AND THE `kind=plan` ESCAPE IS UNAVAILABLE BEHIND A SEAL.** DL-212 requires planning to COMPLETE
before the seal, so a `kind=plan` child transitively ordered behind the seal is a BLOCKING
structural defect. Where recursion is closed, the stopping rule above is the way out — not a
manufactured oracle.

For every child give: id, title, objective, acceptance clauses each marked ORACLE or GUARD, paths
covering where the fix LANDS (not where the defect is visible), crates, `blocked_by`, a
validation_plan naming the NARROWEST command that covers that child alone, `context_blocks` with
`ref:LINE` + `anchor_state` + BYTE-VERIFIED `anchor_text`, and a sizing estimate.

Every symbol you write is a CLAIM: `anchor_state: existing` must resolve against real bytes, so
verify before writing it.

Two droplets that would run the same test command are NOT parallel work — they are serial work you
have not ordered yet, so give one a `blocked_by` (§2.3).

**BEFORE YOU PLAN ANY TOOLING, ASK WHETHER THE REAL CHANGE UNDER THE EXISTING GATE ALREADY ANSWERS
THE QUESTION (HYLLA.md §3, "seek the simplest solution").** If making the change in the repo and
running the tests and gates the repo already has would show whether it works, plan THAT: the change,
then the existing gate. Do NOT plan a harness, driver, fixture recipe, candidate archive, or an
isolated re-implementation that tests the thing outside the repo — it tests the wrong thing, and it
grows its own contracts to review. Measured: a version-bump goal became 57 harness droplets and never
bumped a version. New tooling is justified only when you can name the property the existing gate
CANNOT see, and that name goes in the child's objective.

**RUN IT. A REASON IS AN ARGUMENT; A RED IS EVIDENCE.** Before you write an acceptance clause whose
oracle already exists in the tree, mutate ONLY inside the isolated mutation copy your dispatch names
(methodology §6.3), run the clause's own command there, and PASTE the red — then say what it went
red ON, because a mutant that reds for a different reason than the clause claims is luck, not
discrimination. You never write the live repository. With no copy issued, record the run as OWED in
`unknowns`; where the oracle cannot run yet, say so there and name what must exist first.

**AND RUN EVERY TEST SELECTION ONCE BEFORE WRITING IT DOWN.** Quote every nextest `-E` expression, and
record the count it actually selected. A command that selects zero tests reports `Starting 0 tests`
and reads exactly like a pass. The filter bar is literal: `test(a|b)` selects zero, and the union is
`test(a) + test(b)`.

**Measured across one session: every refuted contract failed on one of these two defects** — an
acceptance naming a property its instrument cannot observe (a presence check for a value check, a
range check for an equality check, two error paths with identical text), or a validation command that
selects zero tests. Each cost a full plan-QA round, and at the two-round cap that can cost the node.
Each dies in seconds against a mutant or a selection count you run yourself.

**EVERY CHILD CARRIES `--parent`, AND OMITTING IT IS NOT COSMETIC.** A droplet minted with no parent
is INVISIBLE to its segment's `require_children_complete` join — the segment then completes while
every leaf is still pending. Pass sizing through `create`'s `--prod-symbols/--prod-loc/--test-loc/
--prod-files` flags; they are planner ESTIMATES, build-QA re-derives them from the diff, and the
disagreement is the signal. A REPAIR to an existing record goes through `node.py replace`, `amend`,
`block`, `unblock` or `anchor` — never through prose for someone else to apply."""

CODEX = """Lead with `VERDICT: SUPPORTED` or `VERDICT: REFUTED` on line one. Keep it short — earlier broad runs ran out of budget before reporting, so scope discipline beats breadth. Give each finding its own severity (BLOCKING / MAJOR / MINOR).

You mutate NOTHING you do not restore in the same run. A lens mutates only inside the isolated copy its dispatch names, never the repository; a builder mutates only its declared paths. Revert every falsifier mutation, and confirm the repository is unchanged with `git status --short` run in the repository."""


def para(title, body):
    return f"\n{title}\n{body}\n" if body else ""


def enumerate_field(rec, key, title):
    items = rec.get(key) or []
    if not items:
        return ""
    lines = "\n".join(f"{i}. {c}" for i, c in enumerate(items, 1))
    return f"\n{title}\n{lines}\n"


def render(rec, persona, note, cascade_dir, codex=False,
           lens_kind="qa-falsification", qa_phase="plan"):
    kind = rec.get("kind") or ""
    obj = rec.get("objective")
    if not obj:
        # A brief with no objective describes no work, and an agent given one invents the task.
        raise SystemExit(f"REFUSED: {rec.get('id')!r} carries no objective — there is no brief "
                         f"to render. Fill the record first.")
    acc = rec.get("acceptance") or []
    if not acc:
        raise SystemExit(f"REFUSED: {rec.get('id')!r} carries no acceptance — a brief with no "
                         f"observable cannot be graded, and the agent would define its own. "
                         f"Fill the record first.")

    out = [f"Work node `{rec['id']}` in {cascade_dir}. Its record is "
           f"`{cascade_dir}/{rec['id']}.json` — read it in full, INCLUDING its `comments` array, "
           f"where corrections and superseding rulings live."]
    shell_only = codex or persona == "codex"
    write = (WRITE_PLANNER if persona == "planner"
             else WRITE_BUILDER if persona == "builder"
             else WRITE_LENS)
    if not shell_only:
        io = IO_CLAUDE
    elif persona == "builder":
        io = IO_SHELL_BUILDER
    else:
        io = IO_SHELL
    out.append(para("STANDING RULES",
                    STANDING.format(io=io, write=write.replace("{repo}", str(REPO_ROOT)))))
    if persona == "builder":
        out.append(para("YOUR ROLE", BUILDER))
    elif persona == "planner":
        out.append(para("YOUR ROLE", PLANNER))
    elif kind in LENS_PREAMBLE:
        # The twin's own objective already opens with this preamble (twin_contract), so restating
        # it here would double it. Naming the lens is what the persona needs.
        out.append(para("YOUR ROLE", f"You are the {kind} lens. You never edit the live repository; "
                                     f"your falsifier mutations happen only in the isolated copy "
                                     f"your dispatch names."))
    elif persona == "lens":
        # RENDERING BY TARGET ID LEAVES A LENS WITH NO ROLE AT ALL. `kind` here is the TARGET's
        # kind — `plan` — so the branch above cannot fire, and a dispatcher that renders
        # `--id <target> --persona lens` produced a brief that never said "you are a lens", never
        # said which lens, and carried none of the falsifier contract. Measured: every supervised
        # Sol dispatch. It only looked fine because the caller's hand-written `--note` happened to
        # carry the role, which is exactly the ungraded layer `brief.py` exists to remove.
        #
        # AND THE LENS AND PHASE MUST BE DECLARED, not defaulted. A fixed
        # `LENS_PREAMBLE["qa-falsification"]` here handed the PROOF twin the falsifier's contract
        # and handed every BUILD twin a question about whether a builder SHOULD run — past tense
        # is the whole difference, and a build lens reading it re-grades the plan instead of the
        # diff.
        table = BUILD_PREAMBLE if qa_phase == "build" else LENS_PREAMBLE
        out.append(para("YOUR ROLE", table[lens_kind]))
    if persona == "codex" or codex:
        out.append(para("REPORTING", CODEX))

    out.append(para("OBJECTIVE", obj))
    out.append(enumerate_field(rec, "acceptance", "ACCEPTANCE — every clause, verbatim from the record"))
    out.append(enumerate_field(rec, "validation_plan", "VALIDATION PLAN — run these, report verbatim, state every selection count"))

    for key, title in (("paths", "EDIT SCOPE — these files and no others"),
                       ("crates", "CRATES")):
        v = rec.get(key) or []
        if v:
            out.append(para(title, "\n".join(f"- {x}" for x in v)))

    cbs = rec.get("context_blocks") or []
    if cbs:
        rows = "\n".join(
            f"- {c.get('ref')} [{c.get('anchor_state')}] {c.get('label') or ''}".rstrip()
            for c in cbs)
        out.append(para("CONTEXT — re-derive every one of these before relying on it", rows))

    if rec.get("blocked_by"):
        out.append(para("ORDERING", "This node was blocked by: " + ", ".join(rec["blocked_by"])))

    if note:
        # Stamped, so a reader can always separate the orchestrator's judgement from the graded
        # record. An unstamped addition is indistinguishable from a clause a twin passed.
        out.append(para("ORCHESTRATOR NOTE — not part of the graded record", note))

    return "\n".join(x for x in out if x).strip() + "\n"


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=(__doc__ or "render a dispatch brief").split("\n")[0])
    ap.add_argument("dir")
    ap.add_argument("--id", required=True)
    ap.add_argument("--persona", default="auto",
                    choices=["auto", "builder", "planner", "lens", "codex"],
                    help="auto reads the record's kind; codex adds the Sol reporting contract")
    ap.add_argument("--codex", action="store_true",
                    help="append the codex reporting contract to any persona. A planner or "
                         "builder reached through `codex exec` needs its ROLE and that contract "
                         "both; --persona codex supplies only the contract.")
    ap.add_argument("--note", default="",
                    help="orchestrator judgement this dispatch needs and the record does not "
                         "carry. Stamped as NOT part of the graded record. If you find yourself "
                         "restating acceptance here, fix the record instead.")
    ap.add_argument("--note-file")
    # WHICH LENS AND WHICH PHASE, when the brief is rendered by TARGET id. Rendering the twin's own
    # id carries both in the record; rendering the target's does not, and a default silently hands
    # the proof twin the falsifier's contract.
    ap.add_argument("--lens-kind", default="qa-falsification",
                    choices=sorted(LENS_PREAMBLE))
    ap.add_argument("--qa-phase", default="plan", choices=("plan", "build"))
    a = ap.parse_args()

    d = pathlib.Path(a.dir)
    p = d / f"{a.id}.json"
    if not p.exists():
        raise SystemExit(f"REFUSED: no node {a.id!r} in {d}")
    rec = json.loads(p.read_text())

    note = pathlib.Path(a.note_file).read_text() if a.note_file else a.note
    persona = a.persona
    if persona == "auto":
        k = rec.get("kind") or ""
        persona = "lens" if k.startswith("qa") else "planner" if k == "plan" else "builder"
    sys.stdout.write(render(rec, persona, note, a.dir, codex=a.codex,
                            lens_kind=a.lens_kind, qa_phase=a.qa_phase))
