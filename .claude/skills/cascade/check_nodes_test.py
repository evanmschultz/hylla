"""Negative tests for check_nodes.py — every rule must FIRE, not just exist.

WHY THIS FILE EXISTS. The validator's first green run was WRONG: it computed
`qa_nodes` and only PRINTED it, certifying a cascade with zero QA nodes. And on
the same day, subagent_gate_test.py was 32/32 green while two real bypasses were
live, because every case exercised the shape the code already handled.

So: a rule with no test that makes it go RED is not a rule. Each case below
mutates a real cascade and asserts the verdict flips.

    python3 -B .claude/skills/cascade/check_nodes_test.py
"""
import json, pathlib, shutil, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
CHECK = HERE / "check_nodes.py"
# pdfcaps is the reference cascade: small, all-pending, GREEN.
SRC = REPO / "docs" / "cascades" / "pdfcaps"


def run(dst) -> tuple[str, str]:
    r = subprocess.run([sys.executable, "-B", str(CHECK), str(dst)],
                       capture_output=True, text=True)
    return ("RED" if r.returncode else "GREEN"), r.stdout


def case(label, expect, mutate):
    """Copy the reference cascade, mutate it, assert the verdict."""
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        shutil.copytree(SRC, dst)
        mutate(dst)
        got, out = run(dst)
        ok = got == expect
        print(f"{'ok  ' if ok else 'FAIL'}  [{expect:5}] {label}")
        if not ok:
            print("        " + out.strip().replace("\n", "\n        "))
        return ok


def edit(dst, name, fn):
    f = dst / name
    n = json.loads(f.read_text())
    fn(n)
    f.write_text(json.dumps(n, indent=2))


def complete(name):
    return lambda d: edit(d, name, lambda n: n.__setitem__("status", "complete"))


def seams(name, value):
    return lambda d: edit(d, name, lambda n: n.__setitem__("seams", value))


def prose(name, text):
    """Append a sentence to acceptance — the field that binds execution."""
    return lambda d: edit(d, name, lambda n: n["acceptance"].append(text))


RESULTS = [
    # --- the reference must be GREEN, or every RED below is meaningless ---
    case("reference cascade is GREEN", "GREEN", lambda _d: None),

    # --- DL-213: `complete` is unclaimable without build-QA twins ---
    case("build droplet complete with no build-QA", "RED", complete("PC-B1.json")),
    case("plan root complete with no build-QA", "RED", complete("cascade.json")),

    # --- §5.3: every kind:plan node needs BOTH plan-QA twins ---
    case("plan-QA twin deleted", "RED",
         lambda d: (d / "PC-plan-qa-proof.json").unlink()),
    case("plan-QA twin mistargeted", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("target_id", "PC-B1"))),

    # --- §5.5 seams: all three refs required; empty list legal ---
    case("empty seams[] is legal", "GREEN", seams("PC-B1.json", [])),
    case("complete seam is legal", "GREEN",
         seams("PC-B1.json", [{"producer_ref": "a.rs:1",
                               "consumer_ref": "b.rs:2",
                               "wire_ref": "c.rs:3"}])),
    case("seam missing wire_ref", "RED",
         seams("PC-B1.json", [{"producer_ref": "a.rs:1",
                               "consumer_ref": "b.rs:2"}])),

    # --- DL-212: a FAILED verdict may not be laundered into `complete` ---
    # The seal was prose only: a QA node marked complete while carrying a
    # refuting verdict left its dependents structurally unblocked, and the
    # checker was GREEN through it. Comments do not bound execution.
    case("qa node complete with a refuting verdict", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: (n.__setitem__("status", "complete"),
                                   n.__setitem__("outcome", {
                                       "verdict": "not supported",
                                       "evidence": [], "ts": "2026-08-09"})))),
    case("qa node complete with a sealing verdict is legal", "GREEN",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: (n.__setitem__("status", "complete"),
                                   n.__setitem__("outcome", {
                                       "verdict": "supported",
                                       "evidence": ["ran it"], "ts": "2026-08-09"})))),
    case("qa node complete with no outcome at all", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("status", "complete"))),

    # --- prose anchors: objective/acceptance bind execution, so they get the
    # structured field's bar. Two round-4 defects hid here — an anchor corrected
    # in context_blocks and left wrong in the sentence above it. ---
    case("prose cites a nonexistent file", "RED",
         prose("PC-B1.json", "see crates/hylla-nope/src/ghost.rs:12")),
    case("prose cites a line past EOF", "RED",
         prose("PC-B1.json", "see crates/hylla-model/src/ids.rs:999999")),
    case("prose cites an ambiguous bare basename", "RED",
         prose("PC-B1.json", "the predicate at apply.rs:1613")),
    case("prose cites a qualified, in-range line", "GREEN",
         prose("PC-B1.json",
               "the predicate at crates/hylla-storage-libsql/src/apply.rs:1613")),
    case("comments are EXEMPT — the append-only audit trail is not rewritten "
         "to satisfy a checker", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n["comments"].append(
             {"ts": "2026-08-09", "author": "orchestrator",
              "body": "withdrawn claim about ghost.rs:99999"}))),

    # --- schema integrity ---
    case("unknown key rejected", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("bogus", 1))),
    case("required key absent (unknowns) rejected", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.pop("unknowns"))),
    case("empty unknowns[] is legal", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("unknowns", []))),
    case("bad anchor_state rejected", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n["context_blocks"][0].__setitem__(
                            "anchor_state", "new — not in tree"))),
    case("filename/id mismatch rejected", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("id", "PC-B99"))),
    case("dangling blocked_by rejected", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-NOPE"]))),
    case("cycle rejected", "RED",
         lambda d: (edit(d, "PC-B1.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-B2"])),
                    edit(d, "PC-B2.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-B1"])))),
    case("invalid JSON rejected", "RED",
         lambda d: (d / "PC-B1.json").write_text("{not json")),
]

print(f"\n{sum(RESULTS)}/{len(RESULTS)} passed")
sys.exit(0 if all(RESULTS) else 1)
