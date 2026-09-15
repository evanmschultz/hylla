"""Which model runs each cascade role, at what effort — HYLLA.md §5's role table as data.

HYLLA.md §5 is the authority; this is its dispatch form. `routing_test.py` holds the two in step, so
a policy change lands in both or the test goes red.

OVERRIDE AT CALL TIME, NEVER BY EDITING THIS FILE:
  CASCADE_ROUTE="builder=opus,plan_falsification=opus@high"   environment
  supervise.py --route builder=opus --route all=opus           argument (wins over the environment)
  CASCADE_CODEX_EXHAUSTED=1                                    every codex-run role takes its fallback
A route names a model and optionally pins an effort with `@`. `all=<model>` sets every role; a named
role in the same spec wins over `all`. An unknown role, model or effort REFUSES — a typo that silently
kept the default would read as a working override.

EFFORT FOLLOWS THE TASK, NOT THE MODEL. Every (role, model) pair carries a ROUTINE and a RISKY effort,
and a record is RISKY when it says `risky: true` or its sizing marks it complex (prod_loc or test_loc
past COMPLEX_LOC, or more than COMPLEX_FILES production files).
"""

import os

MODELS = {
    "sol": {"runner": "codex", "model": "gpt-5.6-sol"},
    "astra": {"runner": "codex", "model": "gpt-6-astra"},
    "opus": {"runner": "claude", "model": "opus"},
}

EFFORTS = ("low", "medium", "high", "xhigh", "max")

ROLES = {
    "planner": {"primary": "astra", "fallback": "opus"},
    "plan_falsification": {"primary": "sol", "fallback": "opus"},
    "plan_proof": {"primary": "opus", "fallback": "opus"},
    "builder": {"primary": "sol", "fallback": "opus"},
    "build_falsification": {"primary": "sol", "fallback": "opus"},
    "build_proof": {"primary": "opus", "fallback": "opus"},
    "investigate": {"primary": "opus", "fallback": "opus"},
}

# (routine, risky) per role and model. Rows HYLLA §5 names are copied from it; the rest scale the
# same way so no pair runs at a single fixed level.
EFFORT = {
    ("planner", "astra"): ("low", "medium"),
    ("planner", "sol"): ("medium", "high"),
    ("planner", "opus"): ("medium", "high"),
    ("plan_falsification", "sol"): ("medium", "high"),
    ("plan_falsification", "astra"): ("medium", "high"),
    ("plan_falsification", "opus"): ("medium", "high"),
    ("plan_proof", "opus"): ("medium", "high"),
    ("plan_proof", "sol"): ("medium", "high"),
    ("builder", "sol"): ("medium", "high"),
    ("builder", "opus"): ("low", "medium"),
    ("builder", "astra"): ("medium", "high"),
    ("build_falsification", "sol"): ("medium", "high"),
    ("build_falsification", "opus"): ("medium", "high"),
    ("build_falsification", "astra"): ("medium", "high"),
    ("build_proof", "opus"): ("medium", "high"),
    ("build_proof", "sol"): ("medium", "high"),
    ("investigate", "opus"): ("medium", "high"),
    ("investigate", "sol"): ("medium", "high"),
}

COMPLEX_LOC = 200
COMPLEX_FILES = 3


class RouteError(ValueError):
    pass


def is_risky(rec):
    if rec.get("risky"):
        return True
    s = rec.get("sizing") or {}
    return ((s.get("prod_loc") or 0) > COMPLEX_LOC or (s.get("test_loc") or 0) > COMPLEX_LOC
            or (s.get("prod_files") or 0) > COMPLEX_FILES)


def parse_spec(spec):
    """`role=model[@effort],…` -> {role: (model, effort|None)}; `all` expands to every role."""
    out, everyone = {}, None
    for part in filter(None, (p.strip() for p in (spec or "").split(","))):
        if "=" not in part:
            raise RouteError(f"route {part!r} is not role=model")
        role, target = (x.strip() for x in part.split("=", 1))
        model, _, effort = target.partition("@")
        if model not in MODELS:
            raise RouteError(f"route {part!r}: unknown model {model!r} (known: {sorted(MODELS)})")
        if effort and effort not in EFFORTS:
            raise RouteError(f"route {part!r}: unknown effort {effort!r} (known: {list(EFFORTS)})")
        if role == "all":
            everyone = (model, effort or None)
        elif role in ROLES:
            out[role] = (model, effort or None)
        else:
            raise RouteError(f"route {part!r}: unknown role {role!r} (known: {sorted(ROLES)} or all)")
    if everyone:
        for role in ROLES:
            out.setdefault(role, everyone)
    return out


def overrides(cli_specs=(), environ=None):
    """The effective overrides: environment first, each `--route` argument layered over it."""
    env = os.environ if environ is None else environ
    merged = parse_spec(env.get("CASCADE_ROUTE", ""))
    for spec in cli_specs:
        merged.update(parse_spec(spec))
    return merged


def resolve(role, rec, routes=None, environ=None):
    """{'model', 'runner', 'model_id', 'effort', 'fallback'} for one dispatch of `role` on `rec`."""
    if role not in ROLES:
        raise RouteError(f"unknown role {role!r}")
    env = os.environ if environ is None else environ
    routes = routes or {}
    model, pinned = ROLES[role]["primary"], None
    if role in routes:
        model, pinned = routes[role]
    elif env.get("CASCADE_CODEX_EXHAUSTED") == "1" and MODELS[model]["runner"] == "codex":
        model = ROLES[role]["fallback"]
    pair = EFFORT.get((role, model))
    if pair is None and not pinned:
        raise RouteError(f"no effort declared for role {role!r} on model {model!r}; pin one with "
                         f"{role}={model}@<effort>")
    effort = pinned or (pair or ("", ""))[1 if is_risky(rec) else 0]
    return {"model": model, "runner": MODELS[model]["runner"], "model_id": MODELS[model]["model"],
            "effort": effort, "fallback": model != ROLES[role]["primary"]}
