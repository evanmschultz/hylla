"""Tests for cascade role routing.

    python3 -B .claude/skills/cascade/routing_test.py
"""
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import routing  # noqa: E402

checks = []


def refuses(fn):
    try:
        fn()
    except routing.RouteError:
        return True
    return False


routine = {"id": "R"}
risky = {"id": "K", "risky": True}
big = {"id": "B", "sizing": {"prod_loc": 400}}

# PLANNERS: Opus by default, tiered medium -> high -> xhigh; the big planner only when the supervisor says so.
root = {"id": "C", "structural_type": "cascade"}
longobj = {"id": "L", "objective": "x" * (routing.LONG_OBJECTIVE + 1)}
p = routing.resolve("planner", routine, environ={})
checks.append(("a routine planner runs Opus 5 at medium", (p["model"], p["model_id"], p["effort"], p["fallback"]) == ("opus", "claude-opus-5", "medium", False)))
checks.append(("a big-plan candidate or a risky planner steps Opus to high",
               routing.resolve("planner", root, environ={})["effort"] == "high"
               and routing.resolve("planner", longobj, environ={})["effort"] == "high"
               and routing.resolve("planner", risky, environ={})["effort"] == "high"))
checks.append(("a risky big-plan candidate on Opus runs xhigh",
               routing.resolve("planner", dict(root, risky=True), environ={})["effort"] == "xhigh"))
checks.append(("an acceptance count alone never changes the planner", routing.resolve("planner", {"acceptance": ["a"] * 20}, environ={})["effort"] == "medium"))
rp = routing.resolve("planner", dict(root, risky=True), environ={}, big=True)
checks.append(("a big risky planner runs Fable 5.1 by pinned id at high",
               (rp["model"], rp["model_id"], rp["runner"], rp["effort"], rp["big"]) == ("fable", "claude-fable-5-1", "claude", "high", True)))
checks.append(("a big planner that is not risky runs Fable at medium",
               routing.resolve("planner", root, environ={}, big=True)["effort"] == "medium"))
checks.append(("Fable declares Opus 5 as the CLI's own fallback model; other routes declare none",
               rp["cli_fallback_id"] == "claude-opus-5" and p["cli_fallback_id"] is None))
fbk = routing.fallback_of("planner", rp)
checks.append(("a failed Fable plan retries on Opus 5 by pinned id at the planner's tier effort",
               (fbk["model"], fbk["model_id"], fbk["fallback"], fbk["effort"]) == ("opus", "claude-opus-5", True, "xhigh")))
# OPENAI FAMILY: Sol plans, astra only when big AND risky; exhausted codex falls to the Anthropic family.
oa = {"CASCADE_PLANNER_FAMILY": "openai"}
checks.append(("the openai family plans on Sol, tiered", (lambda r: (r["model"], r["effort"]))(routing.resolve("planner", root, environ=oa)) == ("sol", "high")))
checks.append(("astra takes a big plan only when it is also risky",
               routing.resolve("planner", root, environ=oa, big=True)["model"] == "sol"
               and routing.resolve("planner", dict(root, risky=True), environ=oa, big=True)["model"] == "astra"))
checks.append(("exhausted codex sends the openai family's planner to Opus, declared a fallback",
               (lambda r: (r["model"], r["fallback"]))(routing.resolve("planner", routine, environ=dict(oa, CASCADE_CODEX_EXHAUSTED="1"))) == ("opus", True)))
checks.append(("an unknown planner family refuses", refuses(lambda: routing.planner_family({"CASCADE_PLANNER_FAMILY": "google"}))))
checks.append(("a Fable share outside 0..1 refuses", refuses(lambda: routing.fable_share({"CASCADE_FABLE_SHARE": "1.5"}))))
checks.append(("Fable may not be routed to any role but planning",
               refuses(lambda: routing.parse_spec("builder=fable@high")) and refuses(lambda: routing.parse_spec("all=fable@high"))))
pin = routing.fallback_of("planner", routing.resolve("planner", routine, routes=routing.parse_spec("planner=opus@max"), environ={}))
checks.append(("a pinned effort survives the retry", pin["effort"] == "max"))
checks.append(("complexity rules apply to planners only",
               routing.resolve("builder", {"structural_type": "cascade"}, environ={})["model"] == "sol"))
checks.append(("a retry route is marked retry so it is never retried again", fbk.get("retry") is True))
pr = routing.fallback_of("plan_proof", routing.resolve("plan_proof", routine, environ={}))
checks.append(("a role whose fallback is its primary still gets one retry, not declared a fallback",
               (pr["model"], pr["fallback"], pr["retry"]) == ("opus", False, True)))
checks.append(("an explicit route is a choice, never marked a fallback",
               routing.resolve("planner", routine, routes=routing.parse_spec("planner=opus"), environ={})["fallback"] is False))
checks.append(("CASCADE_CODEX_EXHAUSTED refuses any value but 1 or 0",
               refuses(lambda: routing.overrides(environ={"CASCADE_CODEX_EXHAUSTED": "true"}))
               and refuses(lambda: routing.resolve("builder", routine, environ={"CASCADE_CODEX_EXHAUSTED": "yes"}))))
checks.append(("an empty effort pin refuses", refuses(lambda: routing.parse_spec("builder=opus@"))))
checks.append(("a role routed twice in one spec refuses", refuses(lambda: routing.parse_spec("builder=opus,builder=sol"))))
checks.append(("a route with no declared effort refuses at startup, not at dispatch",
               refuses(lambda: routing.overrides(["plan_proof=astra"], environ={}))
               and routing.overrides(["plan_proof=astra@medium"], environ={})["plan_proof"] == ("astra", "medium")))
checks.append(("exhausted codex leaves a big Fable planner on Fable",
               routing.resolve("planner", root, environ={"CASCADE_CODEX_EXHAUSTED": "1"}, big=True)["model"] == "fable"))
checks.append(("no Claude model is an alias",
               all(m["model"].startswith("claude-") for m in routing.MODELS.values() if m["runner"] == "claude")))
b = routing.resolve("builder", routine, environ={})
checks.append(("builder defaults to sol at medium", (b["model"], b["runner"], b["effort"]) == ("sol", "codex", "medium")))
checks.append(("a complex droplet counts as risky", routing.resolve("builder", big, environ={})["effort"] == "high"))
checks.append(("a complex but unflagged record keeps its lenses at medium",
               {routing.resolve(r, big, environ={})["effort"]
                for r in ("plan_falsification", "plan_proof", "build_falsification", "build_proof")} == {"medium"}))
checks.append(("a risky-flagged record raises its lenses to high",
               {routing.resolve(r, dict(routine, risky=True), environ={})["effort"]
                for r in ("plan_falsification", "plan_proof", "build_falsification", "build_proof")} == {"high"}))
checks.append(("the cap-exit audit runs on opus at medium", (lambda a: (a["model"], a["effort"]))(
               routing.resolve("audit", routine, environ={})) == ("opus", "medium")))
checks.append(("falsification defaults to sol in both phases",
               {routing.resolve(r, routine, environ={})["model"] for r in ("plan_falsification", "build_falsification")} == {"sol"}))
checks.append(("proof defaults to opus in both phases",
               {routing.resolve(r, routine, environ={})["model"] for r in ("plan_proof", "build_proof")} == {"opus"}))

# CODEX EXHAUSTED: codex roles take the fallback, claude roles are untouched.
ex = {"CASCADE_CODEX_EXHAUSTED": "1"}
fb = routing.resolve("builder", risky, environ=ex)
checks.append(("exhausted codex routes the builder to opus, flagged fallback, effort by risk",
               (fb["model"], fb["runner"], fb["fallback"], fb["effort"]) == ("opus", "claude", True, "medium")))
checks.append(("exhausted codex leaves proof on opus as primary",
               routing.resolve("build_proof", routine, environ=ex)["fallback"] is False))

# OVERRIDES: environment, then CLI; a named role beats `all`; an effort pin wins over the risk tier.
env = {"CASCADE_ROUTE": "all=opus,builder=sol@high"}
r = routing.overrides(environ=env)
checks.append(("all=opus plus a named role", r["planner"] == ("opus", None) and r["builder"] == ("sol", "high")))
cli = routing.overrides(["planner=sol"], environ=env)
checks.append(("a --route argument layers over the environment", cli["planner"] == ("sol", None) and cli["builder"] == ("sol", "high")))
pin = routing.resolve("builder", routine, routes=routing.parse_spec("builder=opus@xhigh"), environ={})
checks.append(("an effort pin overrides the risk tier", (pin["model"], pin["effort"]) == ("opus", "xhigh")))
checks.append(("an override beats CASCADE_CODEX_EXHAUSTED",
               routing.resolve("builder", routine, routes=routing.parse_spec("builder=sol"), environ=ex)["model"] == "sol"))

# REFUSALS: a typo never falls back to the default silently.
checks.append(("unknown model refuses", refuses(lambda: routing.parse_spec("builder=sonnet"))))
checks.append(("unknown role refuses", refuses(lambda: routing.parse_spec("bilder=opus"))))
checks.append(("unknown effort refuses", refuses(lambda: routing.parse_spec("builder=opus@huge"))))
checks.append(("a spec without = refuses", refuses(lambda: routing.parse_spec("opus"))))
checks.append(("an undeclared role/model pair without a pin refuses",
               refuses(lambda: routing.resolve("plan_proof", routine, routes=routing.parse_spec("plan_proof=astra"), environ={}))))

# EVERY DEFAULT AND FALLBACK HAS A DECLARED EFFORT PAIR.
checks.append(("every role's primary and fallback, and every family's planners, carry an effort pair",
               all((role, spec[k]) in routing.EFFORT for role, spec in routing.ROLES.items() for k in ("primary", "fallback"))
               and all(("planner", m) in routing.EFFORT for pair in routing.PLANNERS.values() for m in pair)))

# DRIFT: the primaries match HYLLA.md §5's role table.
hylla = (HERE.parent.parent.parent / "HYLLA.md").read_text(encoding="utf-8")
rows = {m.group(1): m.group(2).strip('"') for m in re.finditer(r'^\s+([A-Za-z-]+),("[^"]*"|[^,]*),', hylla, re.M)}
checks.append(("HYLLA planning row names every family's normal and big planner by pinned id",
               all(routing.MODELS[m]["model"] in rows.get("planning", "") for pair in routing.PLANNERS.values() for m in pair)
               and routing.MODELS[routing.PLANNERS["anthropic"][0]]["model"] == "claude-opus-5"
               and "MEDIUM" in rows.get("planning", "") and "XHIGH" in rows.get("planning", "")
               and f"{int(routing.FABLE_SHARE * 100)}%" in rows.get("planning", "")))
checks.append(("the plan-QA primaries match the qa rows: falsification Sol, proof Opus",
               routing.ROLES["plan_falsification"]["primary"] == "sol" and "sol" in rows.get("qa-falsification", "")
               and routing.ROLES["plan_proof"]["primary"] == "opus" and rows.get("qa-proof", "").strip() == "opus"))
checks.append(("HYLLA builder row names sol", "gpt-5.6-sol" in rows.get("builder", "")
               and routing.MODELS[routing.ROLES["builder"]["primary"]]["model"] == "gpt-5.6-sol"))
checks.append(("HYLLA qa-falsification row names sol", "sol" in rows.get("qa-falsification", "")
               and routing.ROLES["build_falsification"]["primary"] == "sol"))
checks.append(("HYLLA qa-proof row names opus", rows.get("qa-proof", "").strip() == "opus"
               and routing.ROLES["build_proof"]["primary"] == "opus"))
checks.append(("HYLLA names the planning fallback by the id routing pins",
               routing.MODELS[routing.ROLES["planner"]["fallback"]]["model"] in rows.get("planning-FALLBACK", "")))
checks.append(("HYLLA's effort cells match routing's effort pairs",
               "LOW routine, MEDIUM on RISKY" in rows.get("builder-FALLBACK", "")
               and routing.EFFORT[("builder", "opus")] == ("low", "medium")
               and "claude-fable-5-1 MEDIUM, HIGH on RISKY" in rows.get("planning", "")
               and routing.EFFORT[("planner", "fable")] == ("medium", "high")))
checks.append(("HYLLA planning and builder fallbacks name opus",
               "opus" in rows.get("planning-FALLBACK", "") and "opus" in rows.get("builder-FALLBACK", "")
               and routing.ROLES["planner"]["fallback"] == routing.ROLES["builder"]["fallback"] == "opus"))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
