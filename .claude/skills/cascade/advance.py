"""What should be dispatched RIGHT NOW, and for anything refuted, why — in one call.

THE PROBLEM THIS SOLVES: the orchestrator learns an agent returned, then spends a large slice of
its context re-deriving what that return unblocked and what the next step is. A lens refutes, and
finding the finding costs another read. Meanwhile a node whose gate opened sits undispatched because
nobody asked. Every one of those is the orchestrator doing by hand what the record already knows.

So this answers three questions the records can answer mechanically:
  - what is DISPATCHABLE now, by role, with the exact command
  - what is REFUTED and therefore owes a repair, with the finding already extracted
  - what is STUCK and why, so a stall is visible instead of silent

IT NEVER WRITES. It reads records and prints work. `--emit` runs the codex dispatches it printed;
everything needing a Claude-family agent is printed for the orchestrator, because this process
cannot spawn one.

WHY IT IS NOT A SCHEDULER: it has no memory between calls and makes no decision a reader cannot
re-derive from the same records. A stale answer is therefore impossible — there is no state to go
stale — and a wrong answer is a bug in a rule you can read here, not an opaque queue.
"""

import json
import os
import re
import subprocess
import sys

SKILL = os.path.dirname(os.path.abspath(__file__))
# .claude/skills/cascade -> .claude/skills -> .claude -> repo root. THREE levels: two lands on
# `.claude`, where `docs/cascades` does not exist, and every dispatch dies "no node" — a failure
# that looks like a missing record rather than a wrong cwd.
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))


def die(msg: str) -> None:
    print(f"REFUSED: {msg}")
    raise SystemExit(2)


def load(d: str) -> dict:
    """Every record in the directory, keyed by id.

    A record that will not parse is FATAL, never skipped: a frontier computed over a silently
    dropped node advertises work as absent that is merely unreadable, which is the failure this
    file exists to prevent.
    """
    recs = {}
    for f in sorted(os.listdir(d)):
        # `os.listdir` RETURNS DOTFILES; `node.py`'s `glob("*.json")` does not. The supervisor
        # writes `.supervise-status.json` into the cascade dir by default, so without this the
        # frontier reader refuses the whole cascade the moment anyone supervises it.
        if not f.endswith(".json") or f.startswith("."):
            continue
        p = os.path.join(d, f)
        try:
            with open(p, encoding="utf-8") as fh:
                n = json.load(fh)
        except Exception as e:
            die(f"{p} will not parse ({e}). A frontier over a dropped record is a false answer.")
            raise AssertionError("unreachable")
        if "id" not in n:
            die(f"{p} has no `id`.")
        recs[n["id"]] = n
    if not recs:
        die(f"{d} holds no records.")
    return recs


def superseded(n: dict, recs: dict) -> bool:
    return n.get("superseded_by") in recs


def latest(recs: dict, target: str, kind: str, phase: str = "plan"):
    """The live round of a twin: `-r2` when it exists, else the base. Returns (id, record).

    IDS ARE PHASE-SCOPED (§4.6): a planner gets FOUR twins over its life — `-plan-qa-*` and
    `-build-qa-*`. Reading only the plan pair is why build-QA was invisible to this classifier.
    """
    # BUILD-QA HAS NO ROUND CAP (node.py mints `-r3` and beyond), so the live round is the HIGHEST.
    base = f"{target}-{phase}-qa-{kind}"
    rounds = [(int(t[len(base) + 2:]), t) for t in recs
              if t.startswith(base + "-r") and t[len(base) + 2:].isdigit()]
    if rounds:
        tid = max(rounds)[1]
        return tid, recs[tid]
    return (base, recs[base]) if base in recs else (None, None)


def state(rec: dict):
    """The dispatch state of a lens or investigation record.

    A discharged refutation is satisfied. A record `in_progress` with NO outcome is an abandoned claim:
    the supervisor claims before launch, so an agent that dies (a session limit, measured on 26 records
    in one night) leaves it there, and reading it as running strands it forever. Within one supervisor
    run the launched-key set still stops a live job being offered twice.
    """
    if rec.get("discharged"):
        return "complete"
    if rec.get("status") == "in_progress" and not rec.get("outcome"):
        return "pending"
    return rec.get("status")


def plan_round(twin_id) -> int:
    """The round a twin id names: base is 1, `-rN` is N. A round past the DL-237 cap is still capped."""
    m = re.search(r"-r(\d+)$", twin_id or "")
    return int(m.group(1)) if m else (1 if twin_id else 0)


def verdict_of(n: dict) -> str:
    return ((n.get("outcome") or {}).get("verdict")) or "-"


def findings(n: dict, limit: int = 1400) -> str:
    """The refuting text, already extracted — so a repair dispatch does not cost another read."""
    ev = (n.get("outcome") or {}).get("evidence") or []
    body = max((e for e in ev if isinstance(e, str)), key=len, default="")
    if not body:
        for c in reversed(n.get("comments") or []):
            if isinstance(c.get("body"), str) and len(c["body"]) > len(body):
                body = c["body"]
                break
    body = body.strip()
    return (body[:limit] + " …[truncated]") if len(body) > limit else body


INVESTIGATE = {"research": "cas_research", "probe": "cas_probe", "audit": "cas_audit"}


def parent_plan_green(recs: dict, n: dict) -> bool:
    """A sub-planner decomposes only once the planner above it passed plan-QA (methodology §3 step 1).

    Mirrors node.py's create gate, which refuses the children such a dispatch would mint; offering
    the decomposition early spends a planner on a guaranteed refusal.
    """
    g = recs.get(n.get("parent") or "")
    if not g or g.get("kind") != "plan" or g.get("status") == "complete" or superseded(g, recs):
        return True
    for lens in ("proof", "falsification"):
        _, t = latest(recs, g["id"], lens)
        if not t or not (t.get("discharged") or t.get("status") == "complete"):
            return False
    return True


def seals_passed(recs: dict) -> bool:
    """True when every LIVE seal is complete; a cascade with no live seal has not passed.

    A SUPERSEDED SEAL IS NOT A BARRIER. Supersession retires it to `failed`, which is never
    `complete`, so counting it held every builder shut forever behind its successor however that
    successor graded — the seal could only ever be replaced, never passed.
    """
    live = [n for n in recs.values() if n.get("kind") == "seal" and not n.get("superseded_by")]
    return bool(live) and all(s.get("status") == "complete" for s in live)


def within(recs: dict, nid: str, root: str) -> bool:
    """True when <root> is <nid> or on its parent chain. Cycle-safe: a parent ring ends the walk."""
    seen, cur = set(), nid
    while cur and cur not in seen:
        if cur == root:
            return True
        seen.add(cur)
        cur = (recs.get(cur) or {}).get("parent")
    return False


def containing_seal(recs: dict, nid: str):
    """The live seal whose scope holds <nid> (DL-339), or None.

    The nearest ancestor that is a SEGMENT ROOT wins — a seal naming it in `target_id` — so a
    nested segment seals ahead of the segment around it. Past every segment root the droplet
    answers to the whole-cascade seal, the one live seal naming no target.
    """
    live = [n for n in recs.values() if n.get("kind") == "seal" and not n.get("superseded_by")]
    by_root = {}
    for s in sorted(live, key=lambda s: s["id"]):
        if s.get("target_id"):
            by_root.setdefault(s["target_id"], s["id"])
    seen, cur = set(), nid
    while cur and cur not in seen:
        if cur in by_root:
            return by_root[cur]
        seen.add(cur)
        cur = (recs.get(cur) or {}).get("parent")
    whole = [s["id"] for s in live if not s.get("target_id")]
    return whole[0] if len(whole) == 1 else None


def seal_passed_for(recs: dict, nid: str) -> bool:
    """True when the seal containing <nid> is complete.

    PER DROPLET, because a segment seal releases only its own subtree: reading every live seal
    held a stable segment behind siblings still circling on plan-QA, the hold DL-339 lifts. A
    droplet contained by no seal has not passed — no barrier is not an open barrier.
    """
    sid = containing_seal(recs, nid)
    return sid is not None and recs[sid].get("status") == "complete"


def classify(recs: dict) -> dict:
    """Bucket every live node by the ONE action it owes. A node owes at most one."""
    out = {k: [] for k in
           ("seal", "lens_pair", "decompose", "repair", "capped", "builder", "build_qa", "investigate",
            "stuck")}

    def open_blockers(node):
        return [b for b in (node.get("blocked_by") or [])
                if recs.get(b, {}).get("status") != "complete" and not recs.get(b, {}).get("discharged")]

    # A PLANNER'S DECOMPOSITION IS ITS PLAN AND BUILD CHILDREN. Research, probe and audit children are
    # its INPUTS: counting them made a planner that had only asked its questions read as decomposed,
    # so it never decomposed and its lenses graded an empty plan green — measured on two cascade roots.
    children, asking = {}, {}
    for n in recs.values():
        p = n.get("parent")
        if not p or superseded(n, recs) or str(n.get("kind", "")).startswith("qa"):
            continue
        if n.get("kind") in INVESTIGATE:
            if n.get("status") in ("pending", "in_progress") and not open_blockers(n):
                asking.setdefault(p, []).append(n["id"])
        else:
            children.setdefault(p, []).append(n["id"])

    for nid, n in sorted(recs.items()):
        kind = n.get("kind")
        # A COMPLETE BUILD IS NOT FINISHED WORK — IT OWES ITS TWINS (DL-213), and that is the one
        # exception this guard must carry. Skipping every `complete` node made the build-QA arm
        # below unreachable, so a builder's green ended the droplet and no lens ever read the diff.
        if superseded(n, recs) or n.get("status") == "blocked":
            continue
        if n.get("status") == "complete" and kind != "build":
            continue
        # A FAILED planner or seal is TERMINAL: it can never be repaired in place, so offering it a
        # repair sends a planner at history — measured on a cascade whose retired GI-A/GI-B/GI-C trees
        # were queued for repair beside their live successors.
        if n.get("status") == "failed" and kind in ("plan", "seal"):
            continue
        # A FAILED DROPLET THAT NEVER RAN WAS PRUNED — retired with its refuted planner. Reporting it
        # stuck behind its equally retired siblings asks a human about history.
        if n.get("status") == "failed" and kind == "build" and not n.get("outcome"):
            continue

        if kind == "plan":
            pid, prec = latest(recs, nid, "proof")
            fid, frec = latest(recs, nid, "falsification")
            if not prec or not frec:
                out["stuck"].append((nid, "plan node has no twin pair minted"))
                continue
            # A DISCHARGED refutation is terminal but SATISFIED — the finding was repaired at bytes
            # past DL-237's cap, where no rerun is available. Treating it as outstanding reports a
            # closed cap as open work and sends a planner at a node that owes nothing. This mirrors
            # `check_nodes.rule_blocker_is_not_terminal`, which exempts the same shape.
            ps = state(prec)
            fs = state(frec)
            if "failed" in (ps, fs):
                bad_id, bad = (fid, frec) if fs == "failed" else (pid, prec)
                at_cap = plan_round(bad_id) >= 2
                (out["capped"] if at_cap else out["repair"]).append((nid, bad_id, findings(bad)))
            elif ps == "complete" and fs == "complete":
                # A PLANNER BLOCKED ON RESEARCH OR A PROBE DECOMPOSES ONLY AFTER IT LANDS. Offering it
                # early makes it plan without the facts it waits for, and the seal's childless-planner
                # hold lifts at its FIRST child, so an early partial decomposition is never redone.
                waiting = [b for b in (n.get("blocked_by") or [])
                           if recs.get(b, {}).get("status") != "complete"
                           and not recs.get(b, {}).get("discharged")]
                if (not children.get(nid) and not waiting and not asking.get(nid)
                        and parent_plan_green(recs, n)):
                    out["decompose"].append((nid, None, None))
            elif "pending" in (ps, fs):
                # A PLANNER DECOMPOSES BEFORE ITS LENSES GRADE IT. Plan-QA grades the decomposition
                # and gates only planning a further level down (methodology §3 step 1; node.py's
                # create gate refuses child PLANNERS, never droplets). Lensing a childless planner
                # grades a plan nobody has made — measured: five new cascade roots each refuted twice
                # on "zero droplets" and capped without ever being decomposed.
                waiting = [b for b in (n.get("blocked_by") or [])
                           if recs.get(b, {}).get("status") != "complete"
                           and not recs.get(b, {}).get("discharged")]
                if (not children.get(nid) and not waiting and not asking.get(nid)
                        and parent_plan_green(recs, n)):
                    out["decompose"].append((nid, None, None))
                elif children.get(nid):
                    out["lens_pair"].append((nid, pid if ps == "pending" else None,
                                             fid if fs == "pending" else None))

        # A PENDING SEAL IS THE MOST CONSEQUENTIAL DISPATCH IN THE METHOD (DL-212) AND WAS INVISIBLE
        # HERE. Seals were read only to compute `seal_ok`, never classified, so a cascade with
        # planning complete and its seal unrun reported "the tree is at rest" — which reads as
        # finished and is the opposite of the truth: it is the one thing standing between the tree
        # and every builder in it.
        elif kind == "seal":
            blockers = n.get("blocked_by") or []
            # ITS OWN REFUTED LENS IS NOT A DEAD BLOCKER — it is the seal's repair signal, handled
            # below. Counting it here parked a refuted seal as `stuck` and no repair was offered.
            dead = [b for b in blockers
                    if not b.startswith(f"{nid}-")
                    and recs.get(b, {}).get("status") == "failed"
                    and not recs.get(b, {}).get("discharged")]
            if dead:
                out["stuck"].append((nid, f"seal blocked by TERMINAL {', '.join(dead[:2])}"))
                continue
            # A DISCHARGED REFUTATION IS TERMINAL BUT SATISFIED — the finding was repaired at bytes
            # past DL-237's cap, where no rerun exists. Reading it as unmet holds the seal shut
            # forever on work that is genuinely done.
            # ITS OWN TWINS ARE NOT PREREQUISITES. `check_nodes` requires the seal to block on every
            # plan-QA twin INCLUDING its own pair, so counting those as unmet makes a correctly
            # wired seal permanently unready — it would wait on the lenses whose whole job is to
            # grade it.
            if [b for b in blockers
                if not b.startswith(f"{nid}-")
                and recs.get(b, {}).get("status") != "complete"
                and not recs.get(b, {}).get("discharged")]:
                continue  # planning still open; the seal is correctly waiting
            # A PLANNER WITH NO CHILDREN HAS NOT PLANNED. Its twins can all be complete while the
            # tree below it is empty, and a sweep over that tree grades nothing — measured: a
            # cascade root decomposed to zero children and its seal ran both lenses anyway.
            # A SEGMENT SEAL WAITS ONLY ON ITS OWN SUBTREE'S PLANNERS (DL-339): a childless planner
            # elsewhere has not planned work this seal releases, so it cannot hold it.
            scope = n.get("target_id")
            if [p for p in recs.values()
                if p.get("kind") == "plan" and not superseded(p, recs)
                and p.get("status") not in ("complete", "failed")
                and not children.get(p["id"])
                and (not scope or within(recs, p["id"], scope))]:
                continue
            pid, prec = latest(recs, nid, "proof")
            fid, frec = latest(recs, nid, "falsification")
            if not prec or not frec:
                out["seal"].append((nid, None, None))
                continue
            ps = state(prec)
            fs = state(frec)
            if "failed" in (ps, fs):
                bad_id, bad = (fid, frec) if fs == "failed" else (pid, prec)
                at_cap = plan_round(bad_id) >= 2
                (out["capped"] if at_cap else out["repair"]).append((nid, bad_id, findings(bad)))
            elif "pending" in (ps, fs):
                out["lens_pair"].append((nid, pid if ps == "pending" else None,
                                         fid if fs == "pending" else None))

        # RESEARCH, PROBE AND AUDIT NODES WERE NEVER DISPATCHED. Planners are told to mint them, the
        # planner above waits on them, and no bucket offered them — measured: two green cascade roots
        # sat at rest behind their own unrun research. Post-seal ones carry the seal as a blocker.
        elif kind in INVESTIGATE:
            dead = [b for b in (n.get("blocked_by") or [])
                    if recs.get(b, {}).get("status") == "failed" and not recs.get(b, {}).get("discharged")]
            if dead:
                out["stuck"].append((nid, f"blocked by TERMINAL {', '.join(dead[:2])}"))
            elif state(n) == "pending" and not open_blockers(n):
                out["investigate"].append((nid, None, None))

        elif kind == "build":
            blockers = n.get("blocked_by") or []
            dead = [b for b in blockers
                    if recs.get(b, {}).get("status") == "failed" and not recs.get(b, {}).get("discharged")]
            if dead:
                out["stuck"].append((nid, f"blocked by TERMINAL {', '.join(dead[:2])}"))
                continue
            # A DROPLET CAN OWE PLAN-QA TOO: one minted after its planner was graded gets its own
            # pair (mint_twins names it explicitly). The seal blocks on that pair, so an unoffered
            # pair would hold every builder in the cascade with nothing dispatching the lens.
            dpid, dprec = latest(recs, nid, "proof")
            dfid, dfrec = latest(recs, nid, "falsification")
            if n.get("status") == "pending" and dprec and dfrec:
                dps = state(dprec)
                dfs = state(dfrec)
                if "failed" in (dps, dfs):
                    bad_id, bad = (dfid, dfrec) if dfs == "failed" else (dpid, dprec)
                    at_cap = plan_round(bad_id) >= 2
                    (out["capped"] if at_cap else out["repair"]).append((nid, bad_id, findings(bad)))
                    continue
                if "pending" in (dps, dfs):
                    out["lens_pair"].append((nid, dpid if dps == "pending" else None,
                                             dfid if dfs == "pending" else None))
                    continue
            unmet = [b for b in blockers if recs.get(b, {}).get("status") != "complete"]
            # THE BARRIER IS THE SEAL WHOSE SCOPE HOLDS THIS DROPLET (DL-339), not every seal in
            # the cascade: a segment that sealed builds while its siblings are still planned.
            seal_ok = seal_passed_for(recs, nid)
            if n.get("status") == "pending" and not unmet and seal_ok:
                out["builder"].append((nid, None, None))
            # A BUILD THAT IS DONE OWES ITS TWINS, AUTOMATICALLY. DL-213 puts droplet QA on EVERY
            # droplet, routine included, and the deterministic gate is a FLOOR that catches compile
            # and test failure and nothing else — it never substituted for the lens. Firing this
            # from the record rather than from someone noticing is the whole point of the loop.
            # THE BUILDER IS DONE WHEN IT HAS A VERDICT, NOT WHEN THE NODE IS CLOSED — and the two
            # are not the same state. `node.py` REFUSES to close a build whose build-QA twins have
            # no verdict (DL-213), so waiting for `complete` here meant the twins could never be
            # offered and the droplet sat at rest forever. The orchestrator records the builder's
            # outcome at `in_progress`; the lenses then run; only then does the node close.
            elif n.get("status") == "complete" or (
                n.get("status") == "in_progress" and n.get("outcome")):
                bpid, bprec = latest(recs, nid, "proof", "build")
                bfid, bfrec = latest(recs, nid, "falsification", "build")
                if not bprec or not bfrec:
                    out["stuck"].append((nid, "build complete but no build-QA pair minted"))
                elif "failed" in (state(bprec), state(bfrec)):
                    bad_id, bad = ((bfid, bfrec) if state(bfrec) == "failed"
                                   else (bpid, bprec))
                    # NO CAP HERE: DL-237 and DL-292 rule on PLAN rounds only, and node.py mints a third
                    # build-QA round. Capping it parked a repairable droplet as needing a human.
                    # A BUILD REPAIR DISPATCHES A BUILDER, SO IT OBEYS THE SEAL EXACTLY AS A BUILD DOES.
                    # Offering it while a seal is open lets a builder through the repair door ahead of
                    # the DL-212 barrier — and after a post-seal replan it rebuilds against a contract
                    # the new seal has not certified.
                    if seal_ok:
                        out["repair"].append((nid, bad_id, findings(bad)))
                    else:
                        out["stuck"].append((nid, "build repair held — the seal containing it is open"))
                elif "pending" in (state(bprec), state(bfrec)):
                    out["build_qa"].append((nid,
                                            bpid if state(bprec) == "pending" else None,
                                            bfid if state(bfrec) == "pending" else None))
    return out


def report(d: str, emit: bool, only: set) -> int:
    recs = load(d)
    buckets = classify(recs)
    name = os.path.basename(d.rstrip("/"))
    rel = os.path.relpath(d, REPO) if d.startswith(REPO) else d

    print(f"\n=== {name}  ({len(recs)} records)")
    total = sum(len(v) for v in buckets.values())
    if not total:
        print("    nothing dispatchable and nothing stuck — the tree is at rest")
        return 0

    cmds = []
    # WHY A FILTER EXISTS: `decompose` fires on "twins green, zero children", which the records can
    # answer — but a node may be green AND correctly unable to decompose because the producers its
    # acceptance names have no build descendants yet. Those planners refuse, honestly, and a blanket
    # emit re-runs every one of them. Measured: 27 decomposers dispatched, 27 correct refusals, zero
    # children. Filter to the bucket you actually mean.
    if only:
        buckets = {k: (v if k in only else []) for k, v in buckets.items()}

    for nid, pid, fid in buckets["lens_pair"]:
        print(f"  LENS PAIR   {nid}")
        if fid:
            cmds.append(("sol", nid, fid,
                         f"brief.py {rel} --id {nid} --persona lens --codex"))
        if pid:
            print(f"      proof twin {pid} — Claude-family, dispatch via Agent tool")

    for nid, _, _ in buckets["decompose"]:
        print(f"  DECOMPOSE   {nid}  (twins green, zero children)")
        cmds.append(("astra", nid, None, f"brief.py {rel} --id {nid} --persona planner --codex"))

    for nid, bad_id, text in buckets["repair"]:
        print(f"  REPAIR      {nid}  (round 1 refuted by {bad_id})")
        if text:
            first = text.splitlines()[0][:150]
            print(f"      finding: {first}")
        cmds.append(("astra", nid, None, f"brief.py {rel} --id {nid} --persona planner --codex"))

    for nid, bad_id, text in buckets["capped"]:
        print(f"  CAPPED      {nid}  ({bad_id} refuted at round 2 — DL-237 cap)")
        print("      owes a DL-292 supersession or a recorded hold; NOT a third round")
        if text:
            print(f"      finding: {text.splitlines()[0][:150]}")

    for nid, _p, _f in buckets["seal"]:
        scope = recs[nid].get("target_id")
        if scope:
            print(f"  SEAL        {nid}  (segment {scope} planned, blockers satisfied — DL-339)")
            print(f"      mint its twin pair and sweep the {scope} subtree; NO builder under it "
                  "dispatches until both lenses pass")
            continue
        print(f"  SEAL        {nid}  (planning complete, blockers satisfied — THE DL-212 BARRIER)")
        print("      mint its twin pair and run the whole-tree sweep; NO builder dispatches "
              "anywhere in this cascade until both lenses pass")

    for nid, bpid, bfid in buckets["build_qa"]:
        print(f"  BUILD-QA    {nid}  (build complete, twins owed)")
        # FAMILY IS FIXED BY ROLE, IN BOTH PHASES: proof Anthropic, falsification OpenAI. The
        # author's family does not re-route either lens.
        for tid, fam in ((bpid, "Opus"), (bfid, "Sol")):
            if tid:
                print(f"      {tid} — {fam}, dispatch via supervise.py")

    for nid, _, _ in buckets["builder"]:
        print(f"  BUILD       {nid}  (seal passed, blockers complete)")

    for nid, _, _ in buckets["investigate"]:
        print(f"  INVESTIGATE {nid}  ({recs[nid].get('kind')}, blockers complete)")

    for nid, why in buckets["stuck"]:
        print(f"  STUCK       {nid}  — {why}")

    if not cmds:
        return 0
    if not emit:
        print(f"\n{len(cmds)} codex dispatch(es) available; re-run with --emit to launch:")
        for model, nid, _own, brief in cmds:
            print(f"    {model:5} {nid:44} {brief}")  # noqa
        return 0

    scratch = os.environ.get("CASCADE_SCRATCH") or ""
    if not os.path.isdir(scratch):
        die("--emit needs CASCADE_SCRATCH set to an existing scratch directory. Refusing rather "
            "than guessing a path: a brief written somewhere unintended is a dispatch nobody can audit.")
    runner = os.path.join(SKILL, "run_sol.sh")
    if not os.path.isfile(runner):
        die(f"--emit needs {runner}, which is missing.")

    print(f"\n--emit: launching {len(cmds)} codex dispatch(es)")
    for model, nid, own, brief in cmds:
        bf = os.path.join(scratch, f"adv_{nid}.txt")
        rendered = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "brief.py")]
                                  + brief.split()[1:], capture_output=True, text=True, cwd=REPO)
        if rendered.returncode != 0:
            print(f"    SKIPPED {nid}: brief.py exited {rendered.returncode} — {rendered.stderr.strip()[:160]}")
            continue
        note = (f"Dispatched by advance.py. YOUR OWN node id is {own}." if own else
                "Dispatched by advance.py.")
        with open(bf, "w", encoding="utf-8") as fh:
            fh.write(rendered.stdout + "\n\nORCHESTRATOR NOTE — not part of the graded record\n" + note + "\n")
        effort = "high" if model == "sol" else "medium"
        mdl = "gpt-5.6-sol" if model == "sol" else "gpt-6-astra"
        subprocess.Popen([runner, mdl, effort, bf, os.path.join(scratch, f"adv_{nid}"), scratch],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd=REPO)
        print(f"    {model:5} {nid}")
    return 0


if __name__ == "__main__":
    argv = sys.argv[1:]
    emit = "--emit" in argv
    only = set()
    if "--only" in argv:
        i = argv.index("--only")
        if i + 1 >= len(argv):
            die("--only needs a bucket name: lens_pair, decompose, repair, capped, builder, "
                "investigate, stuck")
        only = set(argv[i + 1].split(","))
        argv = argv[:i] + argv[i + 2:]
    args = [a for a in argv if a != "--emit"]
    if not args:
        die("name a cascade directory: advance.py docs/cascades/<name> [--emit]")
    for a in args:
        if not os.path.isdir(a):
            die(f"{a} is not a directory")
        report(a, emit, only)
