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

# DEFAULTS: primaries from HYLLA §5, effort scaled by risk.
p = routing.resolve("planner", routine, environ={})
checks.append(("planner defaults to astra at low", (p["model"], p["effort"], p["fallback"]) == ("astra", "low", False)))
checks.append(("risky planner runs astra at medium", routing.resolve("planner", risky, environ={})["effort"] == "medium"))
b = routing.resolve("builder", routine, environ={})
checks.append(("builder defaults to sol at medium", (b["model"], b["runner"], b["effort"]) == ("sol", "codex", "medium")))
checks.append(("a complex droplet counts as risky", routing.resolve("builder", big, environ={})["effort"] == "high"))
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
checks.append(("every role's primary and fallback carry an effort pair",
               all((role, spec[k]) in routing.EFFORT for role, spec in routing.ROLES.items() for k in ("primary", "fallback"))))

# DRIFT: the primaries match HYLLA.md §5's role table.
hylla = (HERE.parent.parent.parent / "HYLLA.md").read_text(encoding="utf-8")
rows = {m.group(1): m.group(2).strip('"') for m in re.finditer(r'^\s+([A-Za-z-]+),("[^"]*"|[^,]*),', hylla, re.M)}
checks.append(("HYLLA planning row names astra", "gpt-6-astra" in rows.get("planning", "")
               and routing.MODELS[routing.ROLES["planner"]["primary"]]["model"] == "gpt-6-astra"))
checks.append(("HYLLA builder row names sol", "gpt-5.6-sol" in rows.get("builder", "")
               and routing.MODELS[routing.ROLES["builder"]["primary"]]["model"] == "gpt-5.6-sol"))
checks.append(("HYLLA qa-falsification row names sol", "sol" in rows.get("qa-falsification", "")
               and routing.ROLES["build_falsification"]["primary"] == "sol"))
checks.append(("HYLLA qa-proof row names opus", rows.get("qa-proof", "").strip() == "opus"
               and routing.ROLES["build_proof"]["primary"] == "opus"))
checks.append(("HYLLA planning and builder fallbacks name opus",
               "opus" in rows.get("planning-FALLBACK", "") and "opus" in rows.get("builder-FALLBACK", "")
               and routing.ROLES["planner"]["fallback"] == routing.ROLES["builder"]["fallback"] == "opus"))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
