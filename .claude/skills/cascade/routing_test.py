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
rp = routing.resolve("planner", risky, environ={})
checks.append(("a risky planner runs Fable 5.1 by pinned id at high, never xhigh",
               (rp["model"], rp["model_id"], rp["runner"], rp["effort"], rp["fallback"])
               == ("fable", "claude-fable-5-1", "claude", "high", False)))
root_p = routing.resolve("planner", {"structural_type": "cascade"}, environ={})
checks.append(("a cascade root planner that is not risky runs Fable at medium",
               (root_p["model"], root_p["effort"]) == ("fable", "medium")))
checks.append(("Fable declares Opus 5 as the CLI's own fallback model; other routes declare none",
               rp["cli_fallback_id"] == "claude-opus-5" and p["cli_fallback_id"] is None
               and routing.resolve("plan_proof", routine, environ={})["cli_fallback_id"] is None))
checks.append(("a planner with six acceptance clauses is complex",
               routing.resolve("planner", {"acceptance": ["a"] * 6}, environ={})["model"] == "fable"
               and routing.resolve("planner", {"acceptance": ["a"] * 5}, environ={})["model"] == "astra"))
checks.append(("complexity rules apply to planners only",
               routing.resolve("builder", {"structural_type": "cascade"}, environ={})["model"] == "sol"))
fbk = routing.fallback_of("planner", rp)
checks.append(("Fable's fallback is Opus 5 by pinned id, never an alias",
               (fbk["model"], fbk["model_id"], fbk["fallback"], fbk["effort"]) == ("opus", "claude-opus-5", True, "high")))
checks.append(("a non-risky root's fallback planner keeps the routine effort",
               routing.fallback_of("planner", root_p)["effort"] == "medium"))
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
               refuses(lambda: routing.overrides(["all=fable"], environ={}))
               and routing.overrides(["all=fable@medium"], environ={})["builder"] == ("fable", "medium")))
checks.append(("exhausted codex leaves a complex Fable planner on Fable",
               routing.resolve("planner", risky, environ={"CASCADE_CODEX_EXHAUSTED": "1"})["model"] == "fable"))
checks.append(("exhausted codex sends a routine planner to Opus 5 as a fallback",
               (lambda r: (r["model_id"], r["fallback"]))(routing.resolve("planner", routine, environ={"CASCADE_CODEX_EXHAUSTED": "1"}))
               == ("claude-opus-5", True)))
checks.append(("no Claude model is an alias",
               all(m["model"].startswith("claude-") for m in routing.MODELS.values() if m["runner"] == "claude")))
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
checks.append(("every role's primary, complex and fallback models carry an effort pair",
               all((role, spec[k]) in routing.EFFORT for role, spec in routing.ROLES.items()
                   for k in ("primary", "complex", "fallback") if k in spec)))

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
checks.append(("HYLLA names the complex planner and the fallbacks by the ids routing pins",
               routing.MODELS[routing.ROLES["planner"]["complex"]]["model"] in rows.get("planning", "")
               and routing.MODELS[routing.ROLES["planner"]["fallback"]]["model"] in rows.get("planning-FALLBACK", "")))
checks.append(("HYLLA's fallback effort cells match routing's effort pairs",
               "MEDIUM, HIGH on RISKY" in rows.get("planning-FALLBACK", "")
               and routing.EFFORT[("planner", "opus")] == ("medium", "high")
               and "LOW routine, MEDIUM on RISKY" in rows.get("builder-FALLBACK", "")
               and routing.EFFORT[("builder", "opus")] == ("low", "medium")
               and "MEDIUM, HIGH only on RISKY" in rows.get("planning", "")
               and routing.EFFORT[("planner", "fable")] == ("medium", "high")))
checks.append(("HYLLA planning and builder fallbacks name opus",
               "opus" in rows.get("planning-FALLBACK", "") and "opus" in rows.get("builder-FALLBACK", "")
               and routing.ROLES["planner"]["fallback"] == routing.ROLES["builder"]["fallback"] == "opus"))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
