"""Tests for node.py — the refusals are the product, so each must FIRE.

A writer that accepts everything is a file write with extra steps.

    python3 -B .claude/skills/cascade/node_test.py
"""
import json, pathlib, shutil, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
NODE, CHECK = HERE / "node.py", HERE / "check_nodes.py"
SRC = REPO / "docs" / "cascades" / "00-2026-08-09-pdfcaps"


def run(dst, *argv):
    r = subprocess.run([sys.executable, "-B", str(NODE), *argv[:1], str(dst), *argv[1:]],
                       capture_output=True, text=True)
    return r.returncode, (r.stdout + r.stderr)


def case(label, expect, *argv, after=None, pre=None, out_has=None, out_lacks=None):
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        shutil.copytree(SRC, dst)
        if pre:
            prc, pout = run(dst, *pre)
            if prc:
                print(f"FAIL  [setup ] {label} — pre-step refused: {pout.strip()[:160]}")
                return False
        rc, out = run(dst, *argv)
        got = "REFUSE" if rc else "OK"
        ok = (got == expect and (out_has is None or out_has in out)
              and (out_lacks is None or out_lacks not in out))
        if ok and after:
            ok = after(dst)
        print(f"{'ok  ' if ok else 'FAIL'}  [{expect:6}] {label}")
        if not ok:
            print("        " + out.strip().replace("\n", "\n        ")[:300])
        return ok


def node(dst, nid):
    return json.loads((dst / f"{nid}.json").read_text())


def unaccused(dst, nid):
    """The fixture is RED for reasons that predate the new record; only the record is on trial.

    A whole-directory green would test the fixture, not node.py. Absence of FAIL lines is only
    evidence once the validator is proven to have run to completion, hence the RESULT: guard.
    """
    r = subprocess.run([sys.executable, "-B", str(CHECK), str(dst)],
                       capture_output=True, text=True)
    out = (r.stdout + r.stderr).splitlines()
    ran = any(ln.startswith("RESULT:") for ln in out)
    return ran and not [ln for ln in out if "FAIL:" in ln and nid in ln]


R = [
    # --- status transitions are a state machine, not a free field ---
    case("pending -> in_progress", "OK",
         "set", "--id", "PC-B1", "--field", "status", "--value", "in_progress",
         after=lambda d: node(d, "PC-B1")["status"] == "in_progress"),
    case("pending -> complete is illegal (skips in_progress)", "REFUSE",
         "set", "--id", "PC-B1", "--field", "status", "--value", "complete"),
    case("bogus status refused", "REFUSE",
         "set", "--id", "PC-B1", "--field", "status", "--value", "done"),

    # --- the fields the tool does not expose are UNREACHABLE, not merely denied ---
    case("sizing is not settable (DL-152: builder never authors it)", "REFUSE",
         "set", "--id", "PC-B1", "--field", "sizing", "--value", "x"),
    case("comments not settable — append-only via `comment`", "REFUSE",
         "set", "--id", "PC-B1", "--field", "comments", "--value", "[]"),
    case("outcome not settable — has its own transition-checked path", "REFUSE",
         "set", "--id", "PC-B1", "--field", "outcome", "--value", "{}"),
    case("blocked_by not settable — has `block`, which checks existence", "REFUSE",
         "set", "--id", "PC-B1", "--field", "blocked_by", "--value", "[]"),

    # --- comments are append-only BY CONSTRUCTION ---
    case("comment appends and preserves prior entries", "OK",
         "comment", "--id", "PC-B1", "--author", "orchestrator",
         "--body", "second", "--ts", "2026-08-09",
         after=lambda d: node(d, "PC-B1")["comments"][-1]["body"] == "second"),

    # --- DL-212: a refuting verdict cannot be laundered into `complete` ---
    case("refuting verdict + complete refused", "REFUSE",
         "outcome", "--id", "PC-plan-qa-proof", "--verdict", "not supported",
         "--status", "complete", "--ts", "2026-08-09"),
    case("refuting verdict + failed allowed", "OK",
         "outcome", "--id", "PC-plan-qa-proof", "--verdict", "refuted (3)",
         "--status", "failed", "--ts", "2026-08-09",
         after=lambda d: node(d, "PC-plan-qa-proof")["status"] == "failed"),
    case("outcome is written once", "REFUSE",
         "outcome", "--id", "PC-P0", "--verdict", "supported", "--status", "failed",
         "--ts", "2026-08-09", "--evidence", "x",
         pre=("outcome", "--id", "PC-P0", "--verdict", "first",
              "--status", "failed", "--ts", "2026-08-09")),

    # --- blockers must resolve; the checker's dangling rule enforced at WRITE time ---
    case("blocking on a nonexistent node refused", "REFUSE",
         "block", "--id", "PC-B1", "--on", "PC-NOPE"),
    case("self-block refused", "REFUSE",
         "block", "--id", "PC-B1", "--on", "PC-B1"),
    case("legitimate block accepted", "OK",
         "block", "--id", "PC-B1", "--on", "PC-B2",
         after=lambda d: "PC-B2" in node(d, "PC-B1")["blocked_by"]),

    # --- create ---
    case("create refuses an existing id (no silent overwrite)", "REFUSE",
         "create", "--id", "PC-B1", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t", "--objective", "o"),
    case("create refuses a bogus kind", "REFUSE",
         "create", "--id", "PC-NEW", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "wishful", "--title", "t", "--objective", "o"),
    case("QA node without target_id refused", "REFUSE",
         "create", "--id", "PC-NEW-qa-proof", "--cascade", "pdfcaps",
         "--structural-type", "droplet", "--kind", "qa-proof",
         "--title", "t", "--objective", "o", "--qa-phase", "plan"),
    # --- SIZE IS TELEMETRY. A count that vetoes stops being a measurement, and the one remedy a
    # threshold offered produced a half that could not build and a half that could not fail. The
    # number still buys SCRUTINY, so the smell is printed and the write proceeds. ---
    case("a size far past every old threshold is RECORDED, not refused", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "9", "--prod-loc", "480",
         "--test-loc", "600", "--prod-files", "7", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-08-29",
         out_has="SIZE-SMELL prod_symbols 9",
         after=lambda d: node(d, "PC-B1")["sizing_rederived"][-1]["derived"]
         ["prod_symbols"] == 9),
    case("a small size prints no smell", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "1", "--prod-loc", "20",
         "--test-loc", "40", "--prod-files", "1", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-08-29",
         out_lacks="SIZE-SMELL"),
    # Drift is the whole reason QA re-derives; the smell must not gate it either way.
    case("drift is reported beside a smell, never instead of the write", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "9", "--prod-loc", "480",
         "--test-loc", "600", "--prod-files", "7", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-08-29",
         out_has="DRIFT prod_symbols"),

    # --- a prose field reaches the record VERBATIM. A separator with no escape shreds any clause
    # that legitimately contains it, and the wreckage is valid JSON: bare fragments that read as
    # acceptance clauses and assert nothing. Measured on an `rg` alternation and a markdown row. ---
    case("a pipe-bearing acceptance clause survives as ONE clause", "OK",
         "create", "--id", "PC-B10", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t", "--objective", "o",
         "--acceptance", "rg -n 'does not yet|for now|will be' over the file returns ZERO.",
         after=lambda d: node(d, "PC-B10")["acceptance"] ==
         ["rg -n 'does not yet|for now|will be' over the file returns ZERO."]),
    case("repeated --acceptance still yields one element per flag", "OK",
         "create", "--id", "PC-B11", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t", "--objective", "o",
         "--acceptance", "first clause", "--acceptance", "second clause",
         after=lambda d: node(d, "PC-B11")["acceptance"] ==
         ["first clause", "second clause"]),

    case("create emits a record the VALIDATOR accepts", "OK",
         "create", "--id", "PC-B9", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t",
         "--objective", "o", "--blocked-by", "PC-B1",
         after=lambda d: unaccused(d, "PC-B9")),
]

print(f"\n{sum(R)}/{len(R)} passed")
sys.exit(0 if all(R) else 1)
