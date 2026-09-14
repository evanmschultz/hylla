"""Mint the missing QA twins for every gradeable node in a cascade, for one phase.

Phase selects what gets graded: `plan` grades planner nodes, `build` grades the droplets a builder
took. DL-213 owes a lens to EVERY droplet, routine included — the deterministic gate is a floor that
sees compile and test failure and nothing else, so it never substituted for one.

Methodology §4.6: the ORCHESTRATOR authors QA nodes, never the planner — a self-authored twin
lets the author define the test it is graded by. The CONTENT still comes from the target's own
record via node.twin_contract, which is the same derivation regen_twins.py refreshes with; doing
it any other way lets two briefs grade different plans with nothing reporting the split.

Ids are PHASE-SCOPED (`<target>-plan-qa-{proof,falsification}`): an unphased id silently collides
the plan and build pairs and loses one.

Acceptance clauses ride --acceptance one flag per clause through an argv LIST, so a clause quoting
code never traverses a shell.
"""

import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from node import LENS_PREAMBLE, twin_contract  # noqa: E402

NODE = str(HERE / "node.py")
d = pathlib.Path(sys.argv[1])
cascade = sys.argv[2]
phase = sys.argv[3] if len(sys.argv) > 3 else "plan"
# Optional comma-separated id allowlist. Minting a lens for a droplet nobody has built yet buries
# the ones actually owed a verdict, so the caller may name the debt instead of sweeping the tree.
only = set(filter(None, (sys.argv[4] if len(sys.argv) > 4 else "").split(",")))

records = {}
for f in sorted(d.glob("*.json")):
    # Not a record: the supervisor's `.supervise-status.json` lives alongside the tree so a human
    # can watch a live run, and it carries no `id`.
    if f.name.startswith("."):
        continue
    n = json.loads(f.read_text())
    records[n["id"]] = n

made = skipped = failed = 0
# A phase grades the node kind that PRODUCED it: plan-QA grades planners, build-QA grades the
# droplets a builder took. Filtering on "plan" alone left every build droplet lensless, which is
# the DL-213 obligation silently unmet rather than reported.
# A SEAL IS A PLANNING-PHASE GATE AND OWES BOTH LENSES (DL-212, methodology §3 step 2), but no
# tooling path minted them: this filter took `plan` only, and `retwin` refuses a non-lens. The seal
# is the one dispatch that gates every builder in a cascade, so leaving it lensless is the most
# expensive omission the set can have.
TARGET_KIND = {"plan": ("plan", "seal"), "build": ("build",)}[phase]

for nid, n in sorted(records.items()):
    # A DROPLET CONTRACT MINTED AFTER ITS PLANNER WAS GRADED HAS NEVER HAD A LENS. Its planner's
    # pass predates it and a third planner round is capped (DL-237), so without this the seal is
    # asked to open over a contract nobody reviewed. Only an EXPLICITLY NAMED droplet qualifies:
    # a sweep minting plan-QA for every droplet would bury the ones actually owed a verdict.
    named_droplet = phase == "plan" and nid in only and n.get("kind") == "build"
    if n.get("kind") not in TARGET_KIND and not named_droplet:
        continue
    if only and nid not in only:
        continue
    # A twin bound to a terminal-FAILED target with no replacement can never start, so minting one
    # manufactures a permanent validator failure out of nothing. An abandoned branch is retired by
    # superseding it, and the successor is what earns the lens.
    if n.get("status") == "failed" and n.get("superseded_by") not in records:
        print(f"SKIP {nid} — failed and terminal with no replacement; supersede it, then its "
              f"successor takes the lens")
        continue
    for kind in sorted(LENS_PREAMBLE):
        tid = f"{nid}-{phase}-qa-{'proof' if kind == 'qa-proof' else 'falsification'}"
        if tid in records:
            skipped += 1
            continue
        obj, acc = twin_contract(kind, n, phase)
        # A twin is its target's SIBLING, so it carries the TARGET'S parent — not the target, which
        # would make the target's completion wait on its own lens, and not None, which the validator
        # refuses by name (FORMAT.md:133-135). Minting with no parent produced 22 failures in one
        # cascade alone.
        argv = ["python3", "-B", NODE, "create", str(d),
                "--cascade", cascade,
                "--id", tid,
                "--structural-type", "droplet",
                "--kind", kind,
                "--lens", "proof" if kind == "qa-proof" else "falsification",
                "--target-id", nid,
                "--qa-phase", phase,
                "--title", f"{phase}-QA {kind.split('-')[1]} for {nid}",
                "--objective", obj]
        if n.get("parent"):
            argv += ["--parent", n["parent"]]
        for c in acc:
            argv += ["--acceptance", c]
        if n.get("risky"):
            argv.append("--risky")
        r = subprocess.run(argv, capture_output=True, text=True)
        if r.returncode:
            failed += 1
            print(f"FAIL {tid}: {(r.stderr or r.stdout).strip()[:300]}")
        else:
            made += 1
    # SERIALIZE THE PAIR — BUILD PHASE ONLY. Both twins of one target read the same tree and the
    # falsification lens EXECUTES mutations against it, so running them together lets one twin's
    # mutation reach the other's observation; that nearly produced a false BLOCKING once already.
    # The proof twin goes first because it observes an unmutated tree.
    # A PLAN-QA twin MUST carry no blocked_by: the seal blocks on every plan twin, so ordering the
    # pair makes the seal's own pair a 2-cycle and the cascade unorderable (DL-236). Applying this
    # to plan twins turned three GREEN cascades RED.
    pf = f"{nid}-{phase}-qa-proof"
    fa = f"{nid}-{phase}-qa-falsification"
    # A BUILD TWIN WAITS FOR ITS TARGET. Without this the proof twin has an empty `blocked_by` and
    # can grade before the droplet finishes — it would be reading a tree the builder is still
    # writing, and a verdict over half-written bytes is worse than no verdict. A PLAN twin must NOT
    # take this edge: the seal blocks on every plan twin, so ordering one behind its target closes
    # a cycle through the barrier.
    if phase == "build":
        # Bind to the SURVIVOR, not to `nid`. `supersede` repoints existing dependents, but this
        # sweep re-adds the edge from scratch — so binding blindly re-creates an edge onto a record
        # that supersede just retired, and the twin becomes unstartable again on the next run.
        live = nid
        seen = {live}
        while (nxt := records.get(live, {}).get("superseded_by")) and nxt not in seen:
            seen.add(nxt)
            live = nxt
        for t in (pf, fa):
            if not (d / f"{t}.json").exists():
                continue
            subprocess.run(["python3", "-B", NODE, "block", str(d), "--id", t, "--on", live],
                           capture_output=True, text=True)
            # Adding the survivor edge does not remove the retired one, and a twin left blocked on
            # a terminal record can never start however correct its new edge is.
            if live != nid:
                subprocess.run(["python3", "-B", NODE, "unblock", str(d), "--id", t, "--on", nid],
                               capture_output=True, text=True)
    if phase == "build" and (d / f"{pf}.json").exists() and (d / f"{fa}.json").exists():
        subprocess.run(["python3", "-B", NODE, "block", str(d), "--id", fa, "--on", pf],
                       capture_output=True, text=True)

# A twin carries its TARGET'S parent, so repairing a target's parent silently orphans both its
# twins — and the validator then fires on the twins, not on the edit that caused it. Re-aligning by
# hand has been needed after every such repair, thirty-four failures in one cascade alone.
realigned = 0
for nid, n in sorted(records.items()):
    tgt = records.get(n.get("target_id") or "")
    if tgt is None or n.get("kind") not in LENS_PREAMBLE:
        continue
    want = tgt.get("parent")
    # A target legitimately at the cascade root has no parent to inherit; leaving the twin alone is
    # correct there, and writing "null" through this path would need the --null flag, not a value.
    if want and n.get("parent") != want:
        r = subprocess.run(["python3", "-B", NODE, "set", str(d), "--id", nid,
                            "--field", "parent", "--value", want],
                           capture_output=True, text=True)
        if r.returncode == 0:
            realigned += 1
        else:
            print(f"REALIGN FAIL {nid}: {(r.stderr or r.stdout).strip()[:160]}")

print(f"\nminted {made}, already present {skipped}, failed {failed}, "
      f"twin parents realigned {realigned}")
sys.exit(1 if failed else 0)
