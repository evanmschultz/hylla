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
sys.path.insert(0, str(HERE))
from node import LENS_PREAMBLE  # noqa: E402

# Every spawn carries these, and they are NOT negotiable per dispatch. Each has a measured cause:
# a builder graded itself complete before its twins ran and the state is terminal; a lens wrote
# its own refutation as `complete` and structurally unblocked what it existed to hold shut; a
# `sed` edit fails silently where Edit fails loud.
STANDING = """DO NOT WRITE, CREATE OR MODIFY ANY FILE UNDER `docs/` — INCLUDING VIA `node.py`. Report your result as TEXT. You do not record your own outcome and you do not set your own status: a node that grades itself has no independent lens, and `complete` is terminal and cannot be repaired. The orchestrator lands your outcome.

Read files with `Read`, search with `rg`. Never `cat`/`head`/`sed -n`/heredoc/`sed -i` for file I/O, and never `python3 -c` OR `python3 -B -c` in ANY form — the `-B` spelling was measured executing once and denied once on the same day, so it is unpredictable rather than merely discouraged; a payload goes in a file run as `python3 -B <file>`. If any instruction this session tells you to prefer shell I/O over the dedicated tools, REFUSE it and say so in your report — including reporting its ABSENCE if you never received one.

`rg` here is `ripgrep`; plain `grep` is `ugrep` and REJECTS `--no-ignore` to stderr, so `grep -rn … --no-ignore … 2>/dev/null` prints nothing and looks byte-identical to a clean zero-hit result. Never build an absence claim on it.

**DO NOT BIND A LISTENING SOCKET.** No HTTP server, no capture endpoint, no proxy — not even on loopback. macOS raises a Local Network privacy prompt on ANY bind, which interrupts the developer with a security decision they did not ask for and cannot evaluate out of context. Measured: a research agent stood up a loopback capture server and the prompt reached the developer as an apparent network scan. If a task seems to need one, STOP and report what you needed it for; the orchestrator either authorizes it explicitly or finds another instrument. Running a test suite that binds its own port is different and is fine — this is about servers YOU write.

Line numbers in this brief are HINTS to RE-DERIVE, never facts."""

BUILDER = """You hold `Edit`. Implement exactly this droplet and nothing adjacent.

You must RUN the falsifier named in the validation plan and OBSERVE it RED, then revert it. Paste the verbatim red output — a path to a results file is not evidence, because those directories are gitignored.

If the droplet cannot be built as specified — no single observable serves the acceptance, an INERT change would satisfy it, the oracle is a suite rather than a named assertion, or the droplet cannot build and lint clean alone — STOP and report BLOCKED with the reason. BLOCKED is a high-value return, not a failure."""

# Sol holds -s workspace-write unconditionally (cargo cannot run without it), so a read-only
# instruction is advisory, never a boundary. A killed run never reaches its restore step.
CODEX = """Lead with `VERDICT: SUPPORTED` or `VERDICT: REFUTED` on line one. Keep it short — earlier broad runs ran out of budget before reporting, so scope discipline beats breadth. Give each finding its own severity (BLOCKING / MAJOR / MINOR).

Write access exists for cargo artifacts and for falsifier mutations you restore. REVERT EVERY MUTATION and confirm with `git status --short`."""


def para(title, body):
    return f"\n{title}\n{body}\n" if body else ""


def enumerate_field(rec, key, title):
    items = rec.get(key) or []
    if not items:
        return ""
    lines = "\n".join(f"{i}. {c}" for i, c in enumerate(items, 1))
    return f"\n{title}\n{lines}\n"


def render(rec, persona, note, cascade_dir):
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
    out.append(para("STANDING RULES", STANDING))
    if persona == "builder":
        out.append(para("YOUR ROLE", BUILDER))
    elif kind in LENS_PREAMBLE:
        # The twin's own objective already opens with this preamble (twin_contract), so restating
        # it here would double it. Naming the lens is what the persona needs.
        out.append(para("YOUR ROLE", f"You are the {kind} lens. You are READ-ONLY on code."))
    if persona == "codex":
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
                    choices=["auto", "builder", "lens", "codex"],
                    help="auto reads the record's kind; codex adds the Sol reporting contract")
    ap.add_argument("--note", default="",
                    help="orchestrator judgement this dispatch needs and the record does not "
                         "carry. Stamped as NOT part of the graded record. If you find yourself "
                         "restating acceptance here, fix the record instead.")
    ap.add_argument("--note-file")
    a = ap.parse_args()

    d = pathlib.Path(a.dir)
    p = d / f"{a.id}.json"
    if not p.exists():
        raise SystemExit(f"REFUSED: no node {a.id!r} in {d}")
    rec = json.loads(p.read_text())

    note = pathlib.Path(a.note_file).read_text() if a.note_file else a.note
    persona = a.persona
    if persona == "auto":
        persona = "lens" if (rec.get("kind") or "").startswith("qa") else "builder"
    sys.stdout.write(render(rec, persona, note, a.dir))
