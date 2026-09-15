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
past COMPLEX_LOC, or more than COMPLEX_FILES production files). COMPLEX picks the model and RISKY picks
the effort, so a cascade root is planned on Fable at medium and only a risky plan earns Fable high.

A MODEL MAY BE SUBSTITUTED BY THE CLI ITSELF. Fable is launched with `--fallback-model` naming Opus 5,
so an overloaded Fable lands on the newest Opus by our declaration rather than on whatever the CLI
would pick; any other substitution is an escalation, never a result (supervise.run_outcome).
"""

import os

# CLAUDE MODELS ARE PINNED TO FULL IDS. The `opus` alias resolves to whatever the CLI treats as
# current, and a fallback that silently lands on an older Opus is exactly the failure a pinned id
# refuses. Fable runs only headless in a RunDir, never as a built-in Agent-tool subagent.
MODELS = {
    "sol": {"runner": "codex", "model": "gpt-5.6-sol"},
    "astra": {"runner": "codex", "model": "gpt-6-astra"},
    "opus": {"runner": "claude", "model": "claude-opus-5"},
    "fable": {"runner": "claude", "model": "claude-fable-5-1", "cli_fallback": "opus"},
}

EFFORTS = ("low", "medium", "high", "xhigh", "max")

# A role may name a `complex` model, taken instead of `primary` when the record is complex.
ROLES = {
    "planner": {"primary": "astra", "complex": "fable", "fallback": "opus"},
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
    ("planner", "fable"): ("medium", "high"),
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
COMPLEX_ACCEPTANCE = 6


class RouteError(ValueError):
    pass


def is_risky(rec):
    if rec.get("risky"):
        return True
    s = rec.get("sizing") or {}
    return ((s.get("prod_loc") or 0) > COMPLEX_LOC or (s.get("test_loc") or 0) > COMPLEX_LOC
            or (s.get("prod_files") or 0) > COMPLEX_FILES)


def is_complex(role, rec):
    """A planner is complex when risky, a cascade root, or carrying COMPLEX_ACCEPTANCE+ clauses."""
    if is_risky(rec):
        return True
    return role == "planner" and (rec.get("structural_type") == "cascade"
                                  or len(rec.get("acceptance") or []) >= COMPLEX_ACCEPTANCE)


def parse_spec(spec):
    """`role=model[@effort],…` -> {role: (model, effort|None)}; `all` expands to every role."""
    out, everyone, seen = {}, None, set()
    for part in filter(None, (p.strip() for p in (spec or "").split(","))):
        if "=" not in part:
            raise RouteError(f"route {part!r} is not role=model")
        role, target = (x.strip() for x in part.split("=", 1))
        model, at, effort = target.partition("@")
        if model not in MODELS:
            raise RouteError(f"route {part!r}: unknown model {model!r} (known: {sorted(MODELS)})")
        if at and effort not in EFFORTS:
            raise RouteError(f"route {part!r}: unknown effort {effort!r} (known: {list(EFFORTS)})")
        if role in seen:
            raise RouteError(f"route {part!r}: {role!r} is routed twice in one spec")
        seen.add(role)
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
    _exhausted(env)
    merged = parse_spec(env.get("CASCADE_ROUTE", ""))
    for spec in cli_specs:
        merged.update(parse_spec(spec))
    # Refused at startup, not at the first dispatch: a route with no effort would otherwise surface
    # as one failed row while the rest of the run reads as healthy.
    for role, (model, pinned) in merged.items():
        if not pinned and (role, model) not in EFFORT:
            raise RouteError(f"no effort declared for role {role!r} on model {model!r}; pin one with "
                             f"{role}={model}@<effort>")
    return merged


def _exhausted(env):
    value = env.get("CASCADE_CODEX_EXHAUSTED", "")
    if value not in ("", "0", "1"):
        raise RouteError(f"CASCADE_CODEX_EXHAUSTED={value!r}: set 1 or 0, nothing else")
    return value == "1"


def resolve(role, rec, routes=None, environ=None):
    """{'model', 'runner', 'model_id', 'effort', 'fallback', 'complex', 'risky', 'cli_fallback_id'}."""
    if role not in ROLES:
        raise RouteError(f"unknown role {role!r}")
    env = os.environ if environ is None else environ
    routes = routes or {}
    spec = ROLES[role]
    complex_ = is_complex(role, rec)
    default = spec["complex"] if complex_ and "complex" in spec else spec["primary"]
    model, pinned, explicit = default, None, role in routes
    if explicit:
        model, pinned = routes[role]
    elif _exhausted(env) and MODELS[model]["runner"] == "codex":
        model = spec["fallback"]
    pair = EFFORT.get((role, model))
    if pair is None and not pinned:
        raise RouteError(f"no effort declared for role {role!r} on model {model!r}; pin one with "
                         f"{role}={model}@<effort>")
    risky = is_risky(rec)
    effort = pinned or (pair or ("", ""))[1 if risky else 0]
    # An explicit route is a choice, not a fallback: it is neither declared nor marked as one.
    return _route(model, effort, fallback=not explicit and model == spec["fallback"] and model != default,
                  complex_=complex_, risky=risky)


def _route(model, effort, *, fallback, complex_, risky):
    cli = MODELS[model].get("cli_fallback")
    return {"model": model, "runner": MODELS[model]["runner"], "model_id": MODELS[model]["model"],
            "effort": effort, "fallback": fallback, "complex": complex_, "risky": risky,
            "cli_fallback_id": MODELS[cli]["model"] if cli else None}


def fallback_of(role, route):
    """The ONE retry for a run that failed: the role's declared fallback, which may be the same model.

    `retry` marks it so it is never retried again; `fallback` stays true only when the model changed
    or the failed route was already a fallback.
    """
    model = ROLES[role]["fallback"]
    pair = EFFORT.get((role, model))
    return dict(_route(model, pair[1 if route.get("risky") else 0],
                       fallback=model != route["model"] or bool(route.get("fallback")),
                       complex_=route.get("complex", False), risky=route.get("risky", False)),
                retry=True)
