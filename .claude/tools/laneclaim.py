"""Cooperative lane handback data, not authority to transfer or stop a writer.

The operator records no-more-writes on the lane card before use. Observations must
come from the owner and orchestrator's process/git/run readers, not claim JSON.
Explicit orchestrator selection is cooperative, not a sandbox identity boundary.
"""

import json
import math
import posixpath
import re


class ClaimError(ValueError):
    pass


_FIELDS = {"version", "job", "path", "lock_reason", "head", "owner", "target", "issued", "until"}


def _require(ok, message):
    if not ok:
        raise ClaimError(message)


def _canonical(path):
    return (isinstance(path, str) and path.startswith("/") and
            not path.startswith("//") and posixpath.normpath(path) == path)


def _identity(value):
    _require(isinstance(value, dict) and set(value) == {"pid", "start", "executable"},
             "process identity needs pid, start and executable")
    _require(type(value["pid"]) is int and value["pid"] > 1, "invalid process pid")
    _require(isinstance(value["start"], str) and bool(value["start"].strip()),
             "process start observation unavailable")
    _require(_canonical(value["executable"]), "canonical executable observation required")


def _time(value):
    return type(value) in (int, float) and math.isfinite(value)


def _snapshot(observed):
    _require(isinstance(observed, dict), "observations unavailable")
    required = (_FIELDS - {"version", "issued", "until"}) | {
        "clean", "runs", "owner_ancestry", "target_ancestry", "selected_orchestrator"}
    _require(required <= observed.keys(), "incomplete external observations")
    job = observed["job"]
    _require(isinstance(job, str) and re.fullmatch(r"[a-z0-9][a-z0-9-]*", job), "invalid job")
    _require(_canonical(observed["path"]), "canonical lane path required")
    _require(posixpath.basename(observed["path"]) == "wt-" + job, "path does not name job")
    _require(isinstance(observed["head"], str) and
             re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", observed["head"]), "invalid HEAD")
    for name in ("owner", "target", "selected_orchestrator"):
        _identity(observed[name])
    _require(observed["owner"]["pid"] != observed["target"]["pid"], "target must differ from owner")
    for name in ("owner", "target"):
        ancestry = observed[name + "_ancestry"]
        _require(isinstance(ancestry, list) and ancestry and
                 all(type(pid) is int and pid > 0 for pid in ancestry) and
                 len(set(ancestry)) == len(ancestry) and observed[name]["pid"] in ancestry,
                 name + " is not in observed caller ancestry")
    _require(observed["target"] == observed["selected_orchestrator"],
             "target does not match explicitly selected orchestrator identity")
    reason = f"lane pid={observed['owner']['pid']} job={job}"
    _require(observed["lock_reason"] == reason, "owner lock reason mismatch")
    _require(observed["clean"] is True, "lane is dirty or cleanliness unknown")
    _require(type(observed["runs"]) is list and not observed["runs"],
             "lane has known or unknown run bindings")
    return {key: observed[key] for key in _FIELDS - {"version", "issued", "until"}}


def _pairs(pairs):
    obj = {}
    for key, value in pairs:
        _require(key not in obj, "duplicate claim key: " + key)
        obj[key] = value
    return obj


def parse(payload):
    """Reject ambiguous or incomplete claims before comparing external observations."""
    _require(isinstance(payload, str), "claim must be JSON text")
    try:
        claim = json.loads(payload, object_pairs_hook=_pairs)
    except (ValueError, TypeError, RecursionError) as exc:
        raise ClaimError(f"invalid claim JSON: {exc}") from exc
    _require(isinstance(claim, dict) and set(claim) == _FIELDS, "claim fields do not match schema")
    _require(type(claim["version"]) is int and claim["version"] == 1, "unsupported claim version")
    _require(_time(claim["issued"]) and _time(claim["until"]) and
             claim["issued"] < claim["until"], "invalid claim lifetime")
    _identity(claim["owner"])
    _identity(claim["target"])
    return claim


def emit(observed, *, now, until):
    snapshot = _snapshot(observed)
    _require(_time(now) and _time(until) and now < until, "invalid claim lifetime")
    return json.dumps({**snapshot, "version": 1, "issued": now, "until": until},
                      sort_keys=True, allow_nan=False)


def validate(payload, observed, *, now):
    claim = parse(payload)
    snapshot = _snapshot(observed)
    _require(_time(now) and claim["issued"] <= now < claim["until"], "claim is stale or not yet valid")
    for key, value in snapshot.items():
        _require(claim[key] == value, "claim no longer matches observed " + key)
    return claim
