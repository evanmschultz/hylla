"""Regenerate every QA twin's graded contract from its target's CURRENT record.

A twin authored at mint time and never refreshed grades the plan as it was, not as it is. The
twin is the instrument, and an instrument frozen against a superseded contract reports on
nothing.

A refresh is a field repair like any other, so it goes through node.py. Writing the record here
would put a bulk rewrite past the settable set, the write-once outcome, the transition table and
the backtick guard — every refusal that writer exists to make — while still reporting success.

Acceptance clauses ride --value-file: a clause quoting code trips node.py's backtick refusal on
an inline value, and that refusal is aimed at a shell layer nothing here traverses.
"""
import json
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
NODE = HERE / "node.py"

# node.py OWNS the contract, because `node.py rerun` mints a twin and must derive the same one.
# A copy here would let a bulk refresh and a rerun grade different plans with nothing reporting
# the split. node.py builds its parser at import and parses argv only under __main__, so this
# import runs no command; the RECORD is still written only through the subprocess below.
sys.path.insert(0, str(HERE))
from node import BUILD_PREAMBLE, LENS_PREAMBLE as KINDS, twin_contract  # noqa: E402

# A DEFAULT here is a bulk rewrite of a directory the caller never named, and the success line
# cannot tell that run from the intended one. The only safe target is the stated one.
if len(sys.argv) < 2:
    raise SystemExit("regen_twins.py: missing the cascade directory to regenerate\n"
                     "usage: python3 -B regen_twins.py <cascade-dir>")
D = pathlib.Path(sys.argv[1])


def write(nid: str, verb: str, *rest: str) -> None:
    """A refusal ABORTS rather than skipping a twin.

    Continuing past one would leave the corpus half-refreshed with an OK line printed over it,
    and a partially regraded twin set is indistinguishable from a fully regraded one.
    """
    r = subprocess.run([sys.executable, "-B", str(NODE), verb, str(D), "--id", nid, *rest],
                       capture_output=True, text=True)
    if r.returncode:
        print(f"  REFUSED {nid} ({verb}): {(r.stdout + r.stderr).strip()}")
        raise SystemExit(r.returncode)


# A dot-prefixed file is not a record: the supervisor writes `.supervise-status.json` into the
# cascade dir so a human can watch a live run, and reading it here dies on a missing `id`.
recs = {json.loads(p.read_text())["id"]: p
        for p in D.glob("*.json") if not p.name.startswith(".")}
refreshed = stale = 0
for nid, path in sorted(recs.items()):
    r = json.loads(path.read_text())
    if not (r.get("kind") or "").startswith("qa"):
        continue
    tgt_path = recs.get(r.get("target_id"))
    if not tgt_path:
        continue
    t = json.loads(tgt_path.read_text())
    # KIND, never lens: check_nodes.py validates kind against the id suffix and validates lens
    # against nothing, and a live proof twin may carry a null lens — keying on it hands a twin
    # that never declared one the OTHER lens's instructions, silently. twin_contract refuses a
    # kind it holds no preamble for, so an unknown one stops the run rather than minting a
    # brief-less twin.
    phase = r.get("qa_phase") or "plan"
    want_obj, want_acc = twin_contract(r["kind"], t, phase)
    # The BUILD table or the PLAN one — comparing a build twin against the plan preamble reports
    # drift on every pass and rewrites a twin that is already correct.
    base = (BUILD_PREAMBLE if phase == "build" else KINDS)[r["kind"]]
    # A null objective is a real record shape, and `.get(k, "")` returns the None it stored:
    # the endswith below would then die on an AttributeError naming neither the twin nor the
    # field. The TARGET's null is refused by twin_contract above, so `t["objective"]` is safe.
    obj = r.get("objective") or ""
    # Preamble drift is its own staleness: a twin carrying the wrong lens's instructions with
    # an acceptance that happens to match is skipped forever by an acceptance-only compare,
    # and the run prints success over it.
    if r.get("acceptance") == want_acc and obj.endswith(t["objective"]) and obj.startswith(base):
        continue
    # A twin that already RAN graded the old contract; its verdict is now historical, and the
    # replacement rerun is what regrades. Never silently rewrite a recorded verdict's basis.
    if (r.get("outcome") or {}).get("verdict"):
        stale += 1
        print(f"  STALE-BUT-RUN (needs a rerun twin, not a rewrite): {nid}")
        continue
    with tempfile.TemporaryDirectory() as tmp:
        args = ["--field", "acceptance"]
        for i, clause in enumerate(want_acc):
            f = pathlib.Path(tmp) / f"{i}.txt"
            f.write_text(clause, encoding="utf-8")
            args += ["--value-file", str(f)]
        write(nid, "replace", *args)
    write(nid, "set", "--field", "objective", "--value", want_obj)
    refreshed += 1

# The directory leads: a count alone reads the same whichever corpus it was spent on.
print(f"{D}: refreshed {refreshed} unrun twins; {stale} already-run twins left untouched")
