"""Which model runs each cascade role, at what effort — HYLLA.md §5's role table as data.

HYLLA.md §5 is the authority; this is its dispatch form. `routing_test.py` holds the two in step, so
a policy change lands in both or the test goes red.

OVERRIDE AT CALL TIME, NEVER BY EDITING THIS FILE:
  CASCADE_ROUTE="builder=opus,plan_falsification=opus@high"   environment
  supervise.py --route builder=opus --route all=opus           argument (wins over the environment)
  CASCADE_CODEX_EXHAUSTED=1                                    every codex-run role takes its fallback
  CASCADE_PLANNER_FAMILY=anthropic|openai                      which family plans (default anthropic)
A route names a model and optionally pins an effort with `@`. `all=<model>` sets every role; a named
role in the same spec wins over `all`. An unknown role, model or effort REFUSES — a typo that silently
kept the default would read as a working override.

EFFORT FOLLOWS THE TASK, NOT THE MODEL. A record is RISKY when it says `risky: true` or its sizing marks
it complex (prod_loc or test_loc past COMPLEX_LOC, or more than COMPLEX_FILES production files).

PLANNERS SCALE BY PLAN SIZE, AND THE EXPENSIVE MODEL IS RARE. Each family has a normal planner and a big
one: Opus and Fable, Sol and astra. Nothing on a record predicts plan size except being a cascade root
(measured: acceptance count has no signal; objective length a weak one), so "big" is decided by the
supervisor — every root, plus the non-root candidates the orchestrator names — under a declared share
cap. astra additionally requires RISKY. The normal planner tiers medium → high → xhigh, one step each
for being a big-plan candidate and for being risky; a big planner runs medium, high on risky.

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

# (normal planner, big planner) per family.
PLANNERS = {"anthropic": ("opus", "fable"), "openai": ("sol", "astra")}
BIG_ONLY = frozenset(m for _, m in PLANNERS.values())

ROLES = {
    "planner": {"primary": "opus", "fallback": "opus"},
    "plan_falsification": {"primary": "sol", "fallback": "opus"},
    "plan_proof": {"primary": "opus", "fallback": "opus"},
    "builder": {"primary": "sol", "fallback": "opus"},
    "build_falsification": {"primary": "sol", "fallback": "opus"},
    "build_proof": {"primary": "opus", "fallback": "opus"},
    "investigate": {"primary": "opus", "fallback": "opus"},
    # The DL-292 cap exit: one read-only root-cause audit of the SYSTEM per capped cascade.
    "audit": {"primary": "opus", "fallback": "opus"},
}

# A lens grades a contract; SIZE does not make grading harder, only the declared risk does. Builders
# keep the size bump because a large change is harder to WRITE.
LENS_ROLES = frozenset({"plan_falsification", "plan_proof", "build_falsification", "build_proof"})

# (routine, risky) per role and model. A normal planner's pair is its floor; `planner_effort` tiers it.
EFFORT = {
    ("planner", "opus"): ("medium", "high"),
    ("planner", "sol"): ("medium", "high"),
    ("planner", "fable"): ("medium", "high"),
    ("planner", "astra"): ("medium", "high"),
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
    ("audit", "opus"): ("medium", "high"),
}

COMPLEX_LOC = 200
COMPLEX_FILES = 3
# The 70th percentile of objective length over planned records in the live cascades (31 on) — the only
# continuous field with any positive correlation to how big a plan turned out.
LONG_OBJECTIVE = 1100
FABLE_SHARE = 0.2


class RouteError(ValueError):
    pass


def is_risky(rec):
    if rec.get("risky"):
        return True
    s = rec.get("sizing") or {}
    return ((s.get("prod_loc") or 0) > COMPLEX_LOC or (s.get("test_loc") or 0) > COMPLEX_LOC
            or (s.get("prod_files") or 0) > COMPLEX_FILES)


def is_root(rec):
    return rec.get("structural_type") == "cascade"


def is_big_candidate(rec):
    """A plan that may be big: a cascade root, or an objective past LONG_OBJECTIVE."""
    return is_root(rec) or len(rec.get("objective") or "") > LONG_OBJECTIVE


def planner_effort(rec):
    """medium, one step up for a big-plan candidate, one for risky: medium / high / xhigh."""
    return EFFORTS[1 + int(is_big_candidate(rec)) + int(is_risky(rec))]


def fable_share(environ=None):
    env = os.environ if environ is None else environ
    raw = env.get("CASCADE_FABLE_SHARE", "")
    try:
        share = float(raw) if raw else FABLE_SHARE
    except ValueError:
        raise RouteError(f"CASCADE_FABLE_SHARE={raw!r} is not a number")
    if not 0 <= share <= 1:
        raise RouteError(f"CASCADE_FABLE_SHARE={raw!r} must be between 0 and 1")
    return share


def planner_family(environ=None):
    env = os.environ if environ is None else environ
    family = env.get("CASCADE_PLANNER_FAMILY", "") or "anthropic"
    if family not in PLANNERS:
        raise RouteError(f"CASCADE_PLANNER_FAMILY={family!r}: one of {sorted(PLANNERS)}")
    return family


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
    for role, (model, _pin) in out.items():
        # HYLLA §5 retires Fable from every role but planning.
        if model == "fable" and role != "planner":
            raise RouteError(f"route {role}=fable: Fable plans only")
    return out


def overrides(cli_specs=(), environ=None):
    """The effective overrides: environment first, each `--route` argument layered over it."""
    env = os.environ if environ is None else environ
    _exhausted(env)
    planner_family(env)
    fable_share(env)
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


def resolve(role, rec, routes=None, environ=None, big=False):
    """The route for one dispatch of `role` on `rec`. `big`: the supervisor chose the big planner.

    Keys: model, runner, model_id, effort, fallback, big, risky, pinned, cli_fallback_id.
    """
    if role not in ROLES:
        raise RouteError(f"unknown role {role!r}")
    env = os.environ if environ is None else environ
    routes = routes or {}
    spec = ROLES[role]
    risky = is_risky(rec)
    fallback = False
    if role == "planner":
        family = planner_family(env)
        if family == "openai" and _exhausted(env):
            family, fallback = "anthropic", True
        normal, big_model = PLANNERS[family]
        use_big = bool(big) and (family == "anthropic" or risky)
        model = big_model if use_big else normal
    else:
        model = spec["primary"]
        if _exhausted(env) and MODELS[model]["runner"] == "codex":
            model, fallback = spec["fallback"], True
    pinned = None
    if role in routes:
        # An explicit route is a choice, not a fallback: it is neither declared nor marked as one.
        model, pinned = routes[role]
        fallback = False
    use_big = role == "planner" and model in BIG_ONLY
    pair = EFFORT.get((role, model))
    if pair is None and not pinned:
        raise RouteError(f"no effort declared for role {role!r} on model {model!r}; pin one with "
                         f"{role}={model}@<effort>")
    if pinned:
        effort = pinned
    elif role == "planner" and not use_big:
        effort = planner_effort(rec)
    elif role in LENS_ROLES:
        effort = pair[1 if rec.get("risky") else 0]
    else:
        effort = pair[1 if risky else 0]
    return _route(model, effort, fallback=fallback, big=use_big, risky=risky, pinned=bool(pinned),
                  rec=rec)


def _route(model, effort, *, fallback, big, risky, pinned, rec=None):
    cli = MODELS[model].get("cli_fallback")
    return {"model": model, "runner": MODELS[model]["runner"], "model_id": MODELS[model]["model"],
            "effort": effort, "fallback": fallback, "big": big, "risky": risky, "pinned": pinned,
            "cli_fallback_id": MODELS[cli]["model"] if cli else None,
            "tier_effort": planner_effort(rec) if rec is not None else None}


def fallback_of(role, route):
    """The ONE retry for a run that failed: the role's declared fallback, which may be the same model.

    `retry` marks it so it is never retried again; `fallback` stays true only when the model changed
    or the failed route was already a fallback. A pinned effort is kept.
    """
    model = ROLES[role]["fallback"]
    pair = EFFORT.get((role, model))
    # A pin was chosen for one model; carried to another it would run, say, a risky plan at `low`.
    if route.get("pinned") and model == route["model"]:
        effort = route["effort"]
    elif role == "planner":
        effort = route.get("tier_effort") or pair[1 if route.get("risky") else 0]
    else:
        effort = pair[1 if route.get("risky") else 0]
    out = _route(model, effort, fallback=model != route["model"] or bool(route.get("fallback")),
                 big=False, risky=route.get("risky", False),
                 pinned=bool(route.get("pinned")) and model == route["model"])
    out["tier_effort"] = route.get("tier_effort")
    return dict(out, retry=True)
