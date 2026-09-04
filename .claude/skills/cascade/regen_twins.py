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

# A DEFAULT here is a bulk rewrite of a directory the caller never named, and the success line
# cannot tell that run from the intended one. The only safe target is the stated one.
if len(sys.argv) < 2:
    raise SystemExit("regen_twins.py: missing the cascade directory to regenerate\n"
                     "usage: python3 -B regen_twins.py <cascade-dir>")
D = pathlib.Path(sys.argv[1])

# Compared by SUFFIX below, so an edit to this body never reaches a twin already carrying the
# old one: that twin still conforms, is skipped, and keeps the superseded text forever. Editing
# it forks the corpus into two graded contracts with nothing reporting the split.
PROOF = ("Re-derive the target's claims against real bytes. Every cited path, symbol and line "
         "must resolve; every acceptance clause must be traceable to something that actually "
         "runs. Line numbers in the record are HINTS to re-derive, never facts. Use rg -n, never "
         "rg -r — the latter consumes the next token as a REPLACEMENT string and has produced "
         "three false findings.")
FALS = ("Attack to REFUTE. Hunt: an acceptance clause no test can fail; a vacuous shape "
        "(declared-value readback, substring containment, or an expectation derived from the "
        "value under test); a prescribed mutation that never reaches the assertion it grades; a "
        "clause describing an outcome no test can observe; a fabricated path or symbol; "
        "acceptance clauses no SINGLE observable serves, which is two droplets wearing one id; "
        "acceptance an INERT change satisfies; a droplet that cannot build and lint clean alone; "
        "a crate whose acceptance names an unreachable surface. Re-derive the measured counts and "
        "REPORT them, but never refute on a count alone.")
KINDS = {"qa-proof": PROOF, "qa-falsification": FALS}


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


recs = {json.loads(p.read_text())["id"]: p for p in D.glob("*.json")}
refreshed = stale = 0
for nid, path in sorted(recs.items()):
    r = json.loads(path.read_text())
    if not (r.get("kind") or "").startswith("qa"):
        continue
    tgt_path = recs.get(r.get("target_id"))
    if not tgt_path:
        continue
    t = json.loads(tgt_path.read_text())
    want_acc = t.get("acceptance") or ["(target declared none - that is itself a finding)"]
    # KIND, never lens: check_nodes.py validates kind against the id suffix and validates lens
    # against nothing, and a live proof twin may carry a null lens — keying on it hands a twin
    # that never declared one the OTHER lens's instructions, silently.
    if r["kind"] not in KINDS:
        raise SystemExit(f"regen_twins.py: {nid} carries kind {r['kind']!r}; "
                         f"a QA twin is one of {sorted(KINDS)}")
    base = KINDS[r["kind"]]
    want_obj = f"{base} TARGET OBJECTIVE: {t['objective']}"
    # A null objective is a real record shape, and `.get(k, "")` returns the None it stored:
    # the endswith below would then die on an AttributeError naming neither the twin nor the
    # field, and the acceptance read above already uses the or-idiom for the same reason.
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
