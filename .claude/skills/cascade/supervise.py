"""Run the cascade frontier to completion, firing follow-ups, until it needs a human.

WHAT IT IS: `advance.py` answers "what is dispatchable now" once. This keeps asking, launches what
it finds, waits, and asks again — so a planner landing green fires its lens pair without the
orchestrator noticing the transition and typing the next command. It stops on its own when the tree
is at rest or when something needs a ruling.

WHY IT EXISTS: measured this session — a builder was dispatched before its plan-QA lenses passed
because nobody was watching the moment the twins landed, and no mechanism connected the two events.
That is not an attention failure, it is a missing listener. This is the listener.

LOOK INSIDE IT WHILE IT RUNS: it rewrites `--status` (default `<dir>/.supervise-status.json`) every
poll, holding the live roster, what finished, what it launched and why it stopped. Read that file;
never tail the transcripts, which are large by design.

TWO BILLING RULES, BOTH MEASURED, NEITHER OPTIONAL:
  - Claude-family dispatches run `env -u ANTHROPIC_API_KEY claude -p`. With the key set, `claude -p`
    announces that it takes precedence over the claude.ai login and bills the API — HYLLA.md §5 says
    NEVER, and the measurement agrees.
  - They run from a TMP RUNDIR, not the repo. Measured cache-creation for an identical one-word
    reply: 6,311 tokens from a tmp dir, 17,084 from the repo, 69,849 from the repo with `--agent`.
    The persona is injected instead, so context is what we chose rather than whatever the tree loads.

IT NEVER WRITES A RECORD. Agents write their own outcomes; this only launches them and reads state.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

SKILL = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))
sys.path.insert(0, SKILL)

import advance  # noqa: E402

POLL_SECONDS = 20
DEFAULT_MAX = 12


def die(msg: str) -> None:
    print(f"REFUSED: {msg}")
    raise SystemExit(2)


def persona_text(name: str) -> str:
    """The persona body, with its YAML frontmatter stripped.

    Injected rather than loaded, because loading it costs the whole repo instruction tree with it.
    A missing persona is FATAL: a lens running without its contract grades by improvisation.
    """
    p = os.path.join(REPO, ".claude", "agents", f"{name}.md")
    if not os.path.isfile(p):
        die(f"persona {name} not found at {p}")
    body = open(p, encoding="utf-8").read()
    if body.startswith("---"):
        end = body.find("\n---", 3)
        if end != -1:
            body = body[end + 4:]
    return body.strip()


class Job:
    def __init__(self, kind, node, family, proc, rundir, log):
        self.kind, self.node, self.family = kind, node, family
        self.proc, self.rundir, self.log = proc, rundir, log
        self.started = time.time()

    def done(self):
        return self.proc.poll() is not None

    def row(self):
        return {"kind": self.kind, "node": self.node, "family": self.family,
                "elapsed_s": round(time.time() - self.started), "rc": self.proc.poll()}


def launch_codex(model, brief_path, out_prefix, scratch):
    runner = os.path.join(SKILL, "run_sol.sh")
    return subprocess.Popen([runner, model, "high" if model.startswith("gpt-5") else "medium",
                             brief_path, out_prefix, scratch],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd=REPO)


def launch_claude(persona, prompt_path, log_path):
    """Headless Claude in a throwaway RunDir, persona injected, API key stripped."""
    rundir = tempfile.mkdtemp(prefix="cas-run-")
    sysprompt = os.path.join(rundir, "persona.md")
    with open(sysprompt, "w", encoding="utf-8") as fh:
        fh.write(persona_text(persona))
    env = dict(os.environ)
    # BOTH, per the documented precedence: /login ranks LAST, below ANTHROPIC_AUTH_TOKEN and
    # ANTHROPIC_API_KEY, and under `-p` a present key is used with NO approval prompt — silently on
    # API billing. `--bare` is never passed for the same reason: it refuses OAuth outright.
    env.pop("ANTHROPIC_API_KEY", None)
    env.pop("ANTHROPIC_AUTH_TOKEN", None)
    log = open(log_path, "w", encoding="utf-8")
    proc = subprocess.Popen(
        ["claude", "-p", open(prompt_path, encoding="utf-8").read(),
         "--model", "opus", "--output-format", "json",
         "--append-system-prompt-file", sysprompt,
         "--add-dir", REPO,
         # THE ALLOWLIST IS THE BOUNDARY HERE, and that is deliberate. A tmp RunDir loads none of the
         # repo's settings or hooks, so `subagent_gate.py` is NOT protecting this process — pinned
         # authority has to be explicit. Read-only git only; no Edit; `Write` reaches scratch and the
         # repo is refused by `node.py` itself, which is the sole record write path. Without an
         # allowlist every Bash call needs approval, and under `-p` a prompt IS a denial: measured,
         # a lens got `pwd` and nothing else, then correctly reported BLOCKED.
         "--allowedTools",
         "Read", "Grep", "Glob", "Write",
         "Bash(python3 *)", "Bash(rg *)", "Bash(jq *)", "Bash(graphify *)",
         "Bash(git diff*)", "Bash(git status*)", "Bash(git log*)", "Bash(git show*)",
         "--disallowedTools",
         "Edit", "NotebookEdit",
         "Bash(git add*)", "Bash(git commit*)", "Bash(git push*)", "Bash(git checkout*)",
         "Bash(git reset*)", "Bash(git rebase*)", "Bash(git merge*)", "Bash(git stash*)"],
        stdout=log, stderr=subprocess.STDOUT, cwd=rundir, env=env)
    return proc, rundir


def render_brief(cascade_rel, node, persona_flag, scratch, note):
    out = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "brief.py"),
                          cascade_rel, "--id", node] + persona_flag,
                         capture_output=True, text=True, cwd=REPO)
    if out.returncode != 0:
        return None, out.stderr.strip()[:200]
    path = os.path.join(scratch, f"sup_{node}.txt")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(out.stdout + "\n\nORCHESTRATOR NOTE — not part of the graded record\n" + note + "\n")
    return path, None


def plan_work(dirs, only):
    """The frontier across every cascade, as (cascade_dir, bucket, node, extra) rows."""
    rows = []
    for d in dirs:
        buckets = advance.classify(advance.load(d))
        for bucket in ("lens_pair", "repair", "decompose"):
            if only and bucket not in only:
                continue
            for item in buckets[bucket]:
                rows.append((d, bucket, item[0], item))
        for nid, why in buckets["stuck"]:
            rows.append((d, "stuck", nid, why))
        for item in buckets["capped"]:
            rows.append((d, "capped", item[0], item))
    return rows


def write_status(path, state):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(state, fh, indent=2)
    os.replace(tmp, path)


def supervise(dirs, scratch, status_path, max_conc, only, dry, max_cycles):
    running, launched, finished, stop_reason = [], set(), [], None
    cycle = 0

    while True:
        cycle += 1
        rows = plan_work(dirs, only)
        halting = [r for r in rows if r[1] in ("capped", "stuck")]
        # KEYED BY (bucket, node), NOT node. A node that was dispatched as `lens_pair` and comes
        # back REFUTED must be offered again as `repair` — that follow-up is the whole reason this
        # loop exists. Keying on node alone marked it done forever and the supervisor reported
        # "nothing actionable" while two fresh refutations sat unrepaired. Measured.
        actionable = [r for r in rows if r[1] in ("lens_pair", "repair", "decompose")
                      and (r[1], r[2]) not in launched]

        state = {
            "cycle": cycle, "updated": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "running": [j.row() for j in running],
            "launched_total": len(launched), "finished": finished[-25:],
            "actionable_now": [{"bucket": b, "node": n} for _d, b, n, _x in actionable][:40],
            "needs_human": [{"bucket": b, "node": n} for _d, b, n, _x in halting],
            "stop_reason": stop_reason,
        }
        write_status(status_path, state)

        if stop_reason:
            break
        if not running and not actionable:
            stop_reason = ("nothing running and nothing actionable — "
                           + (f"{len(halting)} item(s) need a human" if halting else "tree at rest"))
            continue
        if max_cycles and cycle > max_cycles:
            stop_reason = f"reached --max-cycles {max_cycles}"
            continue

        slots = max_conc - len(running)
        for d, bucket, node, item in actionable[:max(0, slots)]:
            rel = os.path.relpath(d, REPO) if d.startswith(REPO) else d
            if bucket == "lens_pair":
                _nid, pid, fid = item
                # BOTH twins are dispatched, and a node needing only ONE still counts as launched.
                # Marking it either way is load-bearing: `launched` is the only thing stopping the
                # loop re-offering a node forever, so a branch that dispatches nothing and records
                # nothing spins. Measured — the proof-only case did exactly that.
                did = False
                if fid:
                    bp, err = render_brief(rel, node, ["--persona", "lens", "--codex"], scratch,
                                           f"Supervised dispatch. YOUR OWN node id is {fid}.")
                    if bp and not dry:
                        running.append(Job("lens-sol", node, "sol",
                                           launch_codex("gpt-5.6-sol", bp,
                                                        os.path.join(scratch, f"sup_{node}-f"), scratch),
                                           None, None))
                    elif err:
                        finished.append({"node": node, "result": f"sol brief failed: {err}"})
                    elif dry:
                        print(f"DRY lens-sol    {node}")
                    did = True
                if pid:
                    persona = ("cas_fe_qa_proof" if "-FE" in node or "FE-" in node
                               else "cas_rs_qa_proof")
                    bp, err = render_brief(
                        rel, node, ["--persona", "lens"], scratch,
                        f"Supervised dispatch. You are the PLAN-QA PROOF twin. YOUR OWN node id is "
                        f"{pid}. Write your verdict with the Write tool to a file under "
                        f"{scratch}, then land it with node.py outcome --evidence-file. "
                        f"Return only the verdict token, your node id and the evidence path.")
                    if bp and not dry:
                        log = os.path.join(scratch, f"sup_{pid}.claude.json")
                        proc, rundir = launch_claude(persona, bp, log)
                        running.append(Job("lens-opus", node, "opus", proc, rundir, log))
                    elif err:
                        finished.append({"node": node, "result": f"opus brief failed: {err}"})
                    elif dry:
                        print(f"DRY lens-opus   {node}  ({persona})")
                    did = True
                if did:
                    launched.add((bucket, node))
            else:
                bp, err = render_brief(rel, node, ["--persona", "planner", "--codex"], scratch,
                                       "Supervised dispatch. If this node is genuinely atomic or its "
                                       "producers do not exist, create NO children and say so.")
                if bp and not dry:
                    running.append(Job(bucket, node, "astra",
                                       launch_codex("gpt-6-astra", bp,
                                                    os.path.join(scratch, f"sup_{node}"), scratch),
                                       None, None))
                    launched.add((bucket, node))
                elif err:
                    finished.append({"node": node, "result": f"brief failed: {err}"})
                    launched.add((bucket, node))
                elif dry:
                    print(f"DRY {bucket:10} {node}")
                    launched.add((bucket, node))

        if dry:
            stop_reason = "dry run — nothing launched"
            continue

        time.sleep(POLL_SECONDS)
        still = []
        for j in running:
            if j.done():
                finished.append({"node": j.node, "kind": j.kind, "rc": j.proc.returncode,
                                 "elapsed_s": round(time.time() - j.started)})
                if j.rundir and os.path.isdir(j.rundir):
                    shutil.rmtree(j.rundir, ignore_errors=True)
            else:
                still.append(j)
        running = still

    write_status(status_path, state)
    print(f"\nSTOPPED: {stop_reason}")
    print(f"status: {status_path}")
    for h in state["needs_human"]:
        print(f"  NEEDS HUMAN  {h['bucket']:9} {h['node']}")
    return 0


if __name__ == "__main__":
    argv = sys.argv[1:]

    def take(flag, default=None):
        if flag in argv:
            i = argv.index(flag)
            if i + 1 >= len(argv):
                die(f"{flag} needs a value")
            v = argv[i + 1]
            del argv[i:i + 2]
            return v
        return default

    status = take("--status")
    maxc = int(take("--max-concurrent", str(DEFAULT_MAX)))
    cycles = int(take("--max-cycles", "0"))
    onlyv = take("--only")
    only = set(onlyv.split(",")) if onlyv else set()
    dry = "--dry-run" in argv
    argv = [a for a in argv if a != "--dry-run"]
    if not argv:
        die("name at least one cascade directory")
    for a in argv:
        if not os.path.isdir(a):
            die(f"{a} is not a directory")
    scratch = os.environ.get("CASCADE_SCRATCH") or ""
    if not dry and not os.path.isdir(scratch):
        die("CASCADE_SCRATCH must name an existing directory (briefs and captures land there)")
    if not status:
        status = os.path.join(argv[0], ".supervise-status.json")
    raise SystemExit(supervise(argv, scratch, status, maxc, only, dry, cycles))
