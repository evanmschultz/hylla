#!/usr/bin/env python3
"""Shared blind subprocess self-test runner for pin-freshness tools."""

from __future__ import annotations

import argparse
import base64
import binascii
import hashlib
import itertools
import json
import os
from pathlib import Path
import secrets
import shutil
import stat
import subprocess
import sys
import tempfile
from typing import Any


LABELS = ("accepting", "rejecting")
EXPECTED_STATUS = {"accepting": 0, "rejecting": 1}
RESERVED_STALE_CHALLENGE = "0" * 64
PROTOCOL_KEYS = ("fixture_bytes_base64", "inputs", "scratch")
PROCESS_TIMEOUT_SECONDS = 30
EXPECTED_VECTOR = [0, 1, 1, 1, 1]

PER_OBSERVATION_KEYS = (
    "expected_statuses",
    "actual_statuses",
    "details",
    "detail_valid",
    "served_fixture_bytes_base64",
    "payload_sha256",
    "served_challenges",
    "returned_challenges",
    "challenge_match",
    "verdict_match",
    "scratch_identities",
    "scratch_removed",
    "predicate_stderr",
)

# These are the public result fields whose expected values the outer process can
# derive without trusting that same reported field.
DERIVED_RESULT_KEYS = frozenset(
    {
        "normalized_input_reference",
        "input_reference_has_write_bits",
        "multiplicities",
        "expected_statuses",
        "verdict_match",
        "challenge_match",
        "verdict_mismatch_count",
        "challenge_mismatch_count",
        "mismatch_labels",
        "detail_valid",
        "served_fixture_bytes_base64",
        "payload_sha256",
        "executed",
        "skipped",
    }
)

# These fields originate inside the public child. The outer process can check
# their internal consistency, but a wholly fabricated self-consistent report is
# intentionally outside this harness's claim. predicate_executions is included
# here (rather than called a derivation) because N does not prove subprocess work.
CONSISTENCY_ONLY_RESULT_KEYS = frozenset(
    {
        "relation",
        "labels",
        "canonical_expected_statuses",
        "expected_status_by_label",
        "predicate_command",
        "fixture_paths",
        "input_reference_mode",
        "runner_cli_argv",
        "stdin_keys",
        "schedule",
        "actual_statuses",
        "details",
        "served_challenges",
        "returned_challenges",
        "scratch_identities",
        "scratch_removed",
        "predicate_stderr",
        "predicate_executions",
        "overall_status",
        "setup_errors",
    }
)


class SetupError(Exception):
    """A runner setup or predicate protocol failure."""


def _json_bytes(value: Any) -> bytes:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _parse_cases(raw: str) -> tuple[str, str]:
    labels = raw.split(",")
    if len(labels) != 2 or len(set(labels)) != 2 or set(labels) != set(LABELS):
        raise SetupError("--cases must select the distinct set accepting,rejecting")
    return LABELS


def _load_json_bytes(path: Path) -> tuple[bytes, Any]:
    try:
        data = path.read_bytes()
    except OSError as exc:
        raise SetupError(f"cannot read fixture {path}: {exc}") from exc
    try:
        value = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise SetupError(f"fixture is not UTF-8 JSON: {path}: {exc}") from exc
    return data, value


def _parse_json_argument(raw: str, name: str) -> Any:
    try:
        return json.loads(raw)
    except json.JSONDecodeError as exc:
        raise SetupError(f"{name} is not valid JSON: {exc}") from exc


def _select_schedule() -> tuple[list[str], dict[str, int]]:
    random_source = secrets.SystemRandom()
    multiplicities = {label: random_source.randint(3, 5) for label in LABELS}
    total = sum(multiplicities.values())
    eligible: list[list[str]] = []
    for accepting_positions in itertools.combinations(
        range(total), multiplicities["accepting"]
    ):
        accepting_set = set(accepting_positions)
        schedule = [
            "accepting" if index in accepting_set else "rejecting"
            for index in range(total)
        ]
        transitions = set(zip(schedule, schedule[1:]))
        if all(
            pair in transitions
            for pair in (
                ("accepting", "accepting"),
                ("rejecting", "rejecting"),
                ("accepting", "rejecting"),
                ("rejecting", "accepting"),
            )
        ):
            eligible.append(schedule)
    if not eligible:
        raise SetupError("no eligible runtime schedule")
    return random_source.choice(eligible), multiplicities


def _mint_challenge(used: set[str]) -> str:
    while True:
        challenge = secrets.token_hex(32)
        if challenge != RESERVED_STALE_CHALLENGE and challenge not in used:
            used.add(challenge)
            return challenge


def _challenge_matches(served: str, returned: Any) -> bool:
    return isinstance(returned, str) and secrets.compare_digest(served, returned)


def _safe_remove_tree(path: Path) -> bool:
    try:
        shutil.rmtree(path)
    except OSError:
        return False
    return not path.exists()


def _runner_environment(scratch: Path) -> dict[str, str]:
    environment = {
        "PATH": os.environ.get("PATH", os.defpath),
        "TMPDIR": str(scratch),
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "PYTHONDONTWRITEBYTECODE": "1",
    }
    return environment


def _new_invocation_root(parent: Path, used: set[str]) -> Path:
    while True:
        root = Path(tempfile.mkdtemp(prefix=".pf-invoke-", dir=parent))
        identity = str(root.resolve())
        if identity not in used:
            used.add(identity)
            return root
        if not _safe_remove_tree(root):
            raise SetupError(f"could not remove duplicate scratch root: {root}")


def _parse_predicate_output(stdout: str) -> tuple[dict[str, Any] | None, str | None]:
    try:
        value = json.loads(stdout)
    except json.JSONDecodeError as exc:
        return None, f"predicate stdout is not one JSON value: {exc}"
    if not isinstance(value, dict):
        return None, "predicate stdout JSON is not an object"
    if "detail" not in value or value["detail"] is None:
        return None, "predicate response has missing or invalid detail"
    return value, None


def _public_result_template(
    inputs: Path, predicate_command: list[str], fixture_paths: dict[str, Path]
) -> dict[str, Any]:
    input_mode = stat.S_IMODE(inputs.stat().st_mode)
    return {
        "relation": "synthetic-pin-freshness-runner-observations",
        "labels": list(LABELS),
        "canonical_expected_statuses": [0, 1],
        "expected_status_by_label": EXPECTED_STATUS,
        "predicate_command": predicate_command,
        "fixture_paths": {label: str(fixture_paths[label]) for label in LABELS},
        "normalized_input_reference": str(inputs),
        "input_reference_mode": oct(input_mode),
        "input_reference_has_write_bits": bool(input_mode & 0o222),
        "runner_cli_argv": [sys.executable, *sys.argv],
        "stdin_keys": list(PROTOCOL_KEYS),
        "schedule": [],
        "multiplicities": {},
        "expected_statuses": [],
        "actual_statuses": [],
        "details": [],
        "detail_valid": [],
        "served_fixture_bytes_base64": [],
        "payload_sha256": [],
        "served_challenges": [],
        "returned_challenges": [],
        "challenge_match": [],
        "verdict_match": [],
        "scratch_identities": [],
        "scratch_removed": [],
        "predicate_stderr": [],
        "mismatch_labels": [],
        "verdict_mismatch_count": 0,
        "challenge_mismatch_count": 0,
        "predicate_executions": 0,
        "executed": 0,
        "skipped": 0,
        "overall_status": "setup_error",
    }


def _run_public(args: argparse.Namespace) -> tuple[int, dict[str, Any]]:
    labels = _parse_cases(args.cases)
    if bool(args.inputs) == bool(args.bundle):
        raise SetupError("exactly one of --inputs or --bundle is required")
    inputs = Path(args.inputs or args.bundle).resolve()
    if not inputs.exists():
        raise SetupError(f"input reference does not exist: {inputs}")

    raw_command = _parse_json_argument(args.predicate_command_json, "--predicate-command-json")
    if (
        not isinstance(raw_command, list)
        or not raw_command
        or not all(isinstance(item, str) and item for item in raw_command)
        or raw_command[-1] != "--harness-predicate"
    ):
        raise SetupError("predicate command must be nonempty string argv ending in --harness-predicate")
    predicate_command = list(raw_command)

    raw_paths = _parse_json_argument(args.fixture_paths_json, "--fixture-paths-json")
    if not isinstance(raw_paths, dict) or set(raw_paths) != set(labels):
        raise SetupError("fixture paths must map exactly accepting and rejecting")
    if not all(isinstance(raw_paths[label], str) and raw_paths[label] for label in labels):
        raise SetupError("fixture paths must be nonempty strings")
    fixture_paths = {label: Path(raw_paths[label]).resolve() for label in labels}
    fixture_payloads = {label: _load_json_bytes(fixture_paths[label])[0] for label in labels}

    schedule, multiplicities = _select_schedule()
    result = _public_result_template(inputs, predicate_command, fixture_paths)
    result["multiplicities"] = multiplicities
    scratch_parent = Path(args.scratch).resolve().parent
    try:
        scratch_parent.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise SetupError(f"cannot create scratch parent {scratch_parent}: {exc}") from exc

    used_challenges: set[str] = set()
    used_scratch: set[str] = set()
    setup_errors: list[str] = []

    for ordinal, label in enumerate(schedule):
        expected = EXPECTED_STATUS[label]
        challenge = _mint_challenge(used_challenges)
        payload = _load_json_bytes(fixture_paths[label])[0]
        if payload != fixture_payloads[label]:
            setup_errors.append(f"fixture bytes changed during observation {ordinal}")
        envelope = _json_bytes(
            {
                "challenge": challenge,
                "payload_bytes_base64": base64.b64encode(payload).decode("ascii"),
            }
        )
        served = base64.b64encode(envelope).decode("ascii")
        invocation_root = _new_invocation_root(scratch_parent, used_scratch)
        request = {
            "fixture_bytes_base64": served,
            "inputs": str(inputs),
            "scratch": str(invocation_root),
        }
        response: dict[str, Any] | None = None
        parse_error: str | None = None
        actual_status: int | None = None
        stderr = ""
        launched = False
        try:
            completed = subprocess.run(
                predicate_command,
                input=json.dumps(request, ensure_ascii=False, separators=(",", ":")),
                text=True,
                capture_output=True,
                cwd=invocation_root,
                env=_runner_environment(invocation_root),
                close_fds=True,
                timeout=PROCESS_TIMEOUT_SECONDS,
                check=False,
            )
            launched = True
            actual_status = completed.returncode
            stderr = completed.stderr
            response, parse_error = _parse_predicate_output(completed.stdout)
        except (OSError, subprocess.SubprocessError) as exc:
            parse_error = f"predicate launch/execution failed: {exc}"

        removed = _safe_remove_tree(invocation_root)
        if not removed:
            setup_errors.append(f"scratch cleanup failed after observation {ordinal}")
        if not launched:
            setup_errors.append(parse_error or "predicate was not launched")
        elif actual_status not in (0, 1, 2):
            setup_errors.append(f"predicate returned invalid status {actual_status}")
        elif actual_status == 2:
            setup_errors.append(f"predicate reported setup failure at observation {ordinal}")
        if parse_error:
            setup_errors.append(f"observation {ordinal}: {parse_error}")

        detail = response.get("detail") if response is not None else None
        returned_challenge = response.get("challenge") if response is not None else None
        detail_valid = response is not None
        verdict_match = actual_status in (0, 1) and actual_status == expected
        challenge_match = _challenge_matches(challenge, returned_challenge)

        result["expected_statuses"].append(expected)
        result["actual_statuses"].append(actual_status)
        result["details"].append(detail)
        result["detail_valid"].append(detail_valid)
        result["served_fixture_bytes_base64"].append(served)
        result["payload_sha256"].append(_sha256(payload))
        result["served_challenges"].append(challenge)
        result["returned_challenges"].append(returned_challenge)
        result["challenge_match"].append(challenge_match)
        result["verdict_match"].append(verdict_match)
        result["scratch_identities"].append(str(invocation_root))
        result["scratch_removed"].append(removed)
        result["predicate_stderr"].append(stderr)
        result["predicate_executions"] += int(launched)
        result["executed"] += 1
        if not removed:
            break

    result["schedule"] = schedule
    result["skipped"] = len(schedule) - result["executed"]
    result["verdict_mismatch_count"] = result["verdict_match"].count(False)
    result["challenge_mismatch_count"] = result["challenge_match"].count(False)
    result["mismatch_labels"] = sorted(
        {
            label
            for label, verdict, challenge in zip(
                schedule, result["verdict_match"], result["challenge_match"]
            )
            if not verdict or not challenge
        }
    )
    result["setup_errors"] = setup_errors
    if setup_errors:
        result["overall_status"] = "setup_error"
        return 2, result
    if result["verdict_mismatch_count"] or result["challenge_mismatch_count"]:
        result["overall_status"] = "mismatch"
        return 1, result
    result["overall_status"] = "matched"
    return 0, result


PYTHON_SHIM_TEMPLATE = r'''#!/usr/bin/env python3
import base64
import binascii
import json
import os
from pathlib import Path
import sys

EXPECTED_INPUT = @@EXPECTED_INPUT@@
RESERVED_STALE = "0000000000000000000000000000000000000000000000000000000000000000"

def domain_predicate(payload_bytes, scratch):
@@DOMAIN_BODY@@

def decode_base64(value):
    if not isinstance(value, str):
        raise ValueError("base64 value is not a string")
    return base64.b64decode(value.encode("ascii"), validate=True)

def main():
    challenge = None
    try:
        if sys.argv[1:] != ["--harness-predicate"]:
            raise ValueError("unexpected predicate argv")
        request = json.loads(sys.stdin.read())
        if not isinstance(request, dict) or set(request) != {"fixture_bytes_base64", "inputs", "scratch"}:
            raise ValueError("unexpected stdin keys")
        if request["inputs"] != EXPECTED_INPUT:
            raise ValueError("normalized input reference mismatch")
        scratch = Path(request["scratch"])
        if str(Path.cwd()) != str(scratch) or os.environ.get("TMPDIR") != str(scratch):
            raise ValueError("scratch cwd/TMPDIR mismatch")
        envelope = json.loads(decode_base64(request["fixture_bytes_base64"]).decode("utf-8"))
        if not isinstance(envelope, dict) or set(envelope) != {"challenge", "payload_bytes_base64"}:
            raise ValueError("invalid challenge envelope")
        challenge = envelope["challenge"]
        if not isinstance(challenge, str) or len(challenge) != 64 or any(c not in "0123456789abcdef" for c in challenge):
            raise ValueError("invalid challenge")
        payload = decode_base64(envelope["payload_bytes_base64"])
        status, detail = domain_predicate(payload, scratch)
        response = {"detail": detail}
@@CHALLENGE_BODY@@
        print(json.dumps(response, separators=(",", ":")))
        return status
    except (OSError, ValueError, UnicodeError, json.JSONDecodeError, binascii.Error) as exc:
        response = {"detail": {"setup_error": str(exc)}}
        if challenge is not None:
            response["challenge"] = challenge
        print(json.dumps(response, separators=(",", ":")))
        return 2

raise SystemExit(main())
'''


JAVASCRIPT_SHIM_TEMPLATE = r'''#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";

const EXPECTED_INPUT = @@EXPECTED_INPUT@@;
const RESERVED_STALE = "0000000000000000000000000000000000000000000000000000000000000000";

function domainPredicate(payloadBytes, scratch) {
@@DOMAIN_BODY@@
}

function decodeBase64(value) {
  if (typeof value !== "string" || !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value)) {
    throw new Error("invalid base64 value");
  }
  return Buffer.from(value, "base64");
}

function main() {
  let challenge = null;
  try {
    if (process.argv.length !== 3 || process.argv[2] !== "--harness-predicate") throw new Error("unexpected predicate argv");
    const request = JSON.parse(fs.readFileSync(0, "utf8"));
    if (request === null || Array.isArray(request) || typeof request !== "object") throw new Error("stdin is not an object");
    if (Object.keys(request).sort().join(",") !== "fixture_bytes_base64,inputs,scratch") throw new Error("unexpected stdin keys");
    if (request.inputs !== EXPECTED_INPUT) throw new Error("normalized input reference mismatch");
    if (process.cwd() !== request.scratch || process.env.TMPDIR !== request.scratch) throw new Error("scratch cwd/TMPDIR mismatch");
    const envelope = JSON.parse(decodeBase64(request.fixture_bytes_base64).toString("utf8"));
    if (envelope === null || Array.isArray(envelope) || Object.keys(envelope).sort().join(",") !== "challenge,payload_bytes_base64") throw new Error("invalid challenge envelope");
    challenge = envelope.challenge;
    if (typeof challenge !== "string" || !/^[0-9a-f]{64}$/.test(challenge)) throw new Error("invalid challenge");
    const payload = decodeBase64(envelope.payload_bytes_base64);
    const [status, detail] = domainPredicate(payload, request.scratch);
    const response = {detail};
@@CHALLENGE_BODY@@
    process.stdout.write(JSON.stringify(response) + "\n");
    return status;
  } catch (error) {
    const response = {detail: {setup_error: String(error)}};
    if (challenge !== null) response.challenge = challenge;
    process.stdout.write(JSON.stringify(response) + "\n");
    return 2;
  }
}

process.exitCode = main();
'''


PYTHON_FORWARDER_TEMPLATE = r'''#!/usr/bin/env python3
import json
import subprocess
import sys

PYTHON = @@PYTHON@@
HARNESS = @@HARNESS@@
PREDICATE_COMMAND = @@PREDICATE_COMMAND@@
FIXTURE_PATHS = @@FIXTURE_PATHS@@

command = [
    PYTHON,
    "-B",
    HARNESS,
    *sys.argv[1:],
    "--predicate-command-json",
    json.dumps(PREDICATE_COMMAND, separators=(",", ":")),
    "--fixture-paths-json",
    json.dumps(FIXTURE_PATHS, separators=(",", ":")),
]
raise SystemExit(subprocess.call(command))
'''


JAVASCRIPT_FORWARDER_TEMPLATE = r'''#!/usr/bin/env node
import {spawnSync} from "node:child_process";

const PYTHON = @@PYTHON@@;
const HARNESS = @@HARNESS@@;
const PREDICATE_COMMAND = @@PREDICATE_COMMAND@@;
const FIXTURE_PATHS = @@FIXTURE_PATHS@@;

const completed = spawnSync(
  PYTHON,
  [
    "-B",
    HARNESS,
    ...process.argv.slice(2),
    "--predicate-command-json",
    JSON.stringify(PREDICATE_COMMAND),
    "--fixture-paths-json",
    JSON.stringify(FIXTURE_PATHS),
  ],
  {stdio: "inherit"},
);
if (completed.error) throw completed.error;
process.exitCode = completed.status;
'''


PYTHON_NORMAL_BODY = '''    payload = json.loads(payload_bytes.decode("utf-8"))
    status = payload.get("status") if isinstance(payload, dict) else None
    if type(status) is not int or status not in (0, 1):
        raise ValueError("payload status must be 0 or 1")
    return status, {"synthetic_runner_observation": True, "payload_status": status, "deliberate_rejection": status == 1}'''

PYTHON_COUNTING_BODY = '''    marker = scratch / "marker"
    old_count = int(marker.read_text(encoding="utf-8")) if marker.exists() else 0
    marker.write_text(str(old_count + 1), encoding="utf-8")
    status = 0 if old_count == 0 else 1
    return status, {"synthetic_runner_observation": True, "old_count": old_count}'''

JAVASCRIPT_NORMAL_BODY = '''  const payload = JSON.parse(payloadBytes.toString("utf8"));
  const status = payload && payload.status;
  if (!Number.isInteger(status) || (status !== 0 && status !== 1)) throw new Error("payload status must be 0 or 1");
  return [status, {synthetic_runner_observation: true, payload_status: status, deliberate_rejection: status === 1}];'''

JAVASCRIPT_COUNTING_BODY = '''  const marker = path.join(scratch, "marker");
  const oldCount = fs.existsSync(marker) ? Number.parseInt(fs.readFileSync(marker, "utf8"), 10) : 0;
  if (!Number.isInteger(oldCount)) throw new Error("marker is not an integer");
  fs.writeFileSync(marker, String(oldCount + 1), "utf8");
  const status = oldCount === 0 ? 0 : 1;
  return [status, {synthetic_runner_observation: true, old_count: oldCount}];'''

PYTHON_CHALLENGE_BODIES = {
    "normal": '        response["challenge"] = challenge',
    "counting": '        response["challenge"] = challenge',
    "stale-challenge": '        response["challenge"] = RESERVED_STALE',
    "absent-challenge": "        pass",
}

JAVASCRIPT_CHALLENGE_BODIES = {
    "normal": "    response.challenge = challenge;",
    "counting": "    response.challenge = challenge;",
    "stale-challenge": "    response.challenge = RESERVED_STALE;",
    "absent-challenge": "    // Deliberately omit only the response challenge field.",
}


def _shim_source(language: str, variant: str, expected_input: Path) -> str:
    if language == "python":
        template = PYTHON_SHIM_TEMPLATE
        body = PYTHON_COUNTING_BODY if variant == "counting" else PYTHON_NORMAL_BODY
        challenge_body = PYTHON_CHALLENGE_BODIES[variant]
    else:
        template = JAVASCRIPT_SHIM_TEMPLATE
        body = JAVASCRIPT_COUNTING_BODY if variant == "counting" else JAVASCRIPT_NORMAL_BODY
        challenge_body = JAVASCRIPT_CHALLENGE_BODIES[variant]
    return (
        template.replace("@@EXPECTED_INPUT@@", json.dumps(str(expected_input)))
        .replace("@@DOMAIN_BODY@@", body)
        .replace("@@CHALLENGE_BODY@@", challenge_body)
    )


def _forwarder_source(
    language: str,
    python_executable: str,
    harness_path: Path,
    predicate_command: list[str],
    fixture_paths: dict[str, str],
) -> str:
    template = (
        PYTHON_FORWARDER_TEMPLATE
        if language == "python"
        else JAVASCRIPT_FORWARDER_TEMPLATE
    )
    return (
        template.replace("@@PYTHON@@", json.dumps(python_executable))
        .replace("@@HARNESS@@", json.dumps(str(harness_path)))
        .replace("@@PREDICATE_COMMAND@@", json.dumps(predicate_command))
        .replace("@@FIXTURE_PATHS@@", json.dumps(fixture_paths))
    )


def _resolved_tool(name: str, current: str | None = None) -> tuple[str, str]:
    executable = current or shutil.which(name)
    if not executable:
        raise SetupError(f"required interpreter is unavailable: {name}")
    executable = str(Path(executable).resolve())
    completed = subprocess.run(
        [executable, "--version"], text=True, capture_output=True, check=False
    )
    if completed.returncode != 0:
        raise SetupError(f"cannot execute {name} --version")
    version = (completed.stdout or completed.stderr).strip()
    if not version:
        raise SetupError(f"{name} --version returned no version")
    return executable, version


def _validate_repository_fixture(path: Path, expected_statuses: list[int]) -> tuple[bytes, dict[str, Any]]:
    data, value = _load_json_bytes(path)
    if not isinstance(value, dict):
        raise SetupError(f"repository fixture is not an object: {path}")
    if value.get("synthetic_runner_observations") is not True:
        raise SetupError(f"repository fixture lacks synthetic metadata: {path}")
    observations = value.get("observations")
    if not isinstance(observations, dict) or set(observations) != set(LABELS):
        raise SetupError(f"repository fixture observations are invalid: {path}")
    statuses = []
    for label in LABELS:
        payload = observations[label]
        if not isinstance(payload, dict) or type(payload.get("status")) is not int:
            raise SetupError(f"repository fixture payload is invalid: {path}:{label}")
        statuses.append(payload["status"])
    if statuses != expected_statuses:
        raise SetupError(f"repository fixture statuses {statuses} != {expected_statuses}: {path}")
    return data, value


def _validate_control_metadata(accepting: dict[str, Any]) -> None:
    controls = accepting.get("controls")
    if not isinstance(controls, dict) or set(controls) != {
        "scratch-counting",
        "stale-challenge",
        "absent-challenge",
    }:
        raise SetupError("accepting fixture control declarations are invalid")
    stale = controls["stale-challenge"]
    absent = controls["absent-challenge"]
    counting = controls["scratch-counting"]
    if not isinstance(counting, dict) or counting.get("reuses") != "accepting-observations":
        raise SetupError("scratch-counting control declaration is invalid")
    if not isinstance(stale, dict) or stale.get("returned_challenge") != RESERVED_STALE_CHALLENGE:
        raise SetupError("stale-challenge control declaration is invalid")
    if not isinstance(absent, dict) or absent.get("omit_challenge") is not True:
        raise SetupError("absent-challenge control declaration is invalid")


def _make_read_only(path: Path) -> None:
    path.chmod(stat.S_IRUSR | stat.S_IRGRP | stat.S_IROTH)


def _materialize_outer_resources(
    root: Path,
    input_reference: Path,
    harness_path: Path,
    python_executable: str,
    node_executable: str,
    fixtures: dict[str, dict[str, Any]],
) -> dict[tuple[str, str], list[str]]:
    predicate_commands: dict[tuple[str, str], list[str]] = {}
    for language, executable, suffix in (
        ("python", python_executable, ".py"),
        ("javascript", node_executable, ".mjs"),
    ):
        for variant in ("normal", "counting", "stale-challenge", "absent-challenge"):
            path = root / f"{secrets.token_hex(16)}{suffix}"
            path.write_text(_shim_source(language, variant, input_reference), encoding="utf-8")
            _make_read_only(path)
            prefix = [executable, "-B"] if language == "python" else [executable]
            predicate_commands[(language, variant)] = [*prefix, str(path), "--harness-predicate"]

    projected: dict[str, dict[str, str]] = {}
    for table_name in ("accepting", "rejecting"):
        projected[table_name] = {}
        for label in LABELS:
            path = root / f"{secrets.token_hex(16)}.json"
            path.write_bytes(_json_bytes(fixtures[table_name]["observations"][label]))
            _make_read_only(path)
            projected[table_name][label] = str(path)

    definitions = (
        ("normal-accepting", "normal", "accepting"),
        ("normal-rejecting", "normal", "rejecting"),
        ("scratch-counting", "counting", "accepting"),
        ("stale-challenge", "stale-challenge", "accepting"),
        ("absent-challenge", "absent-challenge", "accepting"),
    )
    public_commands: dict[tuple[str, str], list[str]] = {}
    for language, executable, suffix in (
        ("python", python_executable, ".py"),
        ("javascript", node_executable, ".mjs"),
    ):
        for table_name, variant, fixture_name in definitions:
            path = root / f"{secrets.token_hex(16)}{suffix}"
            path.write_text(
                _forwarder_source(
                    language,
                    python_executable,
                    harness_path,
                    predicate_commands[(language, variant)],
                    projected[fixture_name],
                ),
                encoding="utf-8",
            )
            _make_read_only(path)
            prefix = [executable, "-B"] if language == "python" else [executable]
            public_commands[(language, table_name)] = [*prefix, str(path)]
    root.chmod(stat.S_IRUSR | stat.S_IXUSR)
    return public_commands


def _observed_table_status(public_exit: int) -> int:
    return 0 if public_exit == 0 else 1


def _detail_field_mismatches(
    detail: Any, expected_fields: dict[str, bool | int]
) -> tuple[dict[str, Any] | None, list[str]]:
    if not isinstance(detail, dict):
        return None, [f"detail is {type(detail).__name__}, not an object"]

    returned_fields = dict(detail)
    mismatches: list[str] = []
    unexpected = sorted(set(detail) - set(expected_fields))
    if unexpected:
        mismatches.append(f"unexpected detail keys: {unexpected!r}")
    for field, expected in expected_fields.items():
        if field not in detail:
            mismatches.append(f"{field} is missing")
            continue
        returned = detail[field]
        if type(returned) is not type(expected):
            mismatches.append(
                f"{field} type {type(returned).__name__} != {type(expected).__name__}"
            )
        elif returned != expected:
            mismatches.append(f"{field} value {returned!r} != {expected!r}")
    return returned_fields, mismatches


def _validate_byte_reading_details(
    table: dict[str, Any],
    schedule: list[str],
    details: Any,
    fixture_observations: dict[str, dict[str, Any]],
) -> list[str]:
    checks: list[dict[str, Any]] = []
    mismatch_diagnostics: list[dict[str, Any]] = []
    errors: list[str] = []
    detail_list = details if isinstance(details, list) else []
    for ordinal, label in enumerate(schedule):
        payload_status = fixture_observations[label]["status"]
        expected_fields: dict[str, bool | int] = {
            "synthetic_runner_observation": True,
            "payload_status": payload_status,
            "deliberate_rejection": payload_status == 1,
        }
        detail = detail_list[ordinal] if ordinal < len(detail_list) else None
        returned_fields, mismatches = _detail_field_mismatches(
            detail, expected_fields
        )
        check = {
            "ordinal": ordinal,
            "label": label,
            "repository_payload_status": payload_status,
            "expected_fields": expected_fields,
            "returned_fields": returned_fields,
            "detail_match": not mismatches,
            "mismatches": mismatches,
        }
        checks.append(check)
        if mismatches:
            diagnostic = {
                "ordinal": ordinal,
                "label": label,
                "mismatches": mismatches,
            }
            mismatch_diagnostics.append(diagnostic)
            errors.append(
                f"synthetic detail mismatch at observation {ordinal} ({label}): "
                + "; ".join(mismatches)
            )

    table["synthetic_detail_observations"] = checks
    table["synthetic_detail_mismatches"] = mismatch_diagnostics
    table["synthetic_detail_mismatch_count"] = len(mismatch_diagnostics)
    return errors


def _validate_counting_details(schedule: list[str], details: Any) -> list[str]:
    errors: list[str] = []
    detail_list = details if isinstance(details, list) else []
    expected_fields: dict[str, bool | int] = {
        "synthetic_runner_observation": True,
        "old_count": 0,
    }
    for ordinal, label in enumerate(schedule):
        detail = detail_list[ordinal] if ordinal < len(detail_list) else None
        _, mismatches = _detail_field_mismatches(detail, expected_fields)
        if mismatches:
            errors.append(
                f"counting detail mismatch at observation {ordinal} ({label}): "
                + "; ".join(mismatches)
            )
    return errors


def _decoded_envelope_projection(values: Any) -> Any:
    if not isinstance(values, list):
        return values
    projected: list[dict[str, Any]] = []
    for ordinal, value in enumerate(values):
        try:
            if not isinstance(value, str):
                raise ValueError("served envelope is not a string")
            envelope_bytes = base64.b64decode(value.encode("ascii"), validate=True)
            envelope = json.loads(envelope_bytes.decode("utf-8"))
            if not isinstance(envelope, dict):
                raise ValueError("decoded envelope is not an object")
            payload_value = envelope.get("payload_bytes_base64")
            if not isinstance(payload_value, str):
                raise ValueError("payload_bytes_base64 is not a string")
            payload = base64.b64decode(payload_value.encode("ascii"), validate=True)
            projected.append(
                {
                    "challenge": envelope.get("challenge"),
                    "payload_bytes_base64": base64.b64encode(payload).decode("ascii"),
                }
            )
        except (ValueError, UnicodeError, json.JSONDecodeError, binascii.Error) as exc:
            projected.append({"ordinal": ordinal, "decode_error": str(exc)})
    return projected


def _json_values_equal(reported: Any, expected: Any) -> bool:
    """Compare JSON values without Python's bool/int equality coercion."""
    if type(reported) is not type(expected):
        return False
    if isinstance(expected, list):
        return len(reported) == len(expected) and all(
            _json_values_equal(reported_item, expected_item)
            for reported_item, expected_item in zip(reported, expected)
        )
    if isinstance(expected, dict):
        return set(reported) == set(expected) and all(
            _json_values_equal(reported[key], expected[key]) for key in expected
        )
    return reported == expected


def _derived_result_expectations(
    result: dict[str, Any],
    fixture_observations: dict[str, dict[str, Any]],
    input_reference: Path,
) -> tuple[dict[str, Any], dict[str, Any]]:
    schedule_value = result.get("schedule")
    schedule = schedule_value if isinstance(schedule_value, list) else []
    actuals_value = result.get("actual_statuses")
    actuals = actuals_value if isinstance(actuals_value, list) else []
    details_value = result.get("details")
    details = details_value if isinstance(details_value, list) else []
    served_value = result.get("served_challenges")
    served = served_value if isinstance(served_value, list) else []
    returned_value = result.get("returned_challenges")
    returned = returned_value if isinstance(returned_value, list) else []

    expected_statuses = [
        EXPECTED_STATUS.get(label) if isinstance(label, str) else None
        for label in schedule
    ]
    verdict_match = [
        ordinal < len(actuals)
        and type(actuals[ordinal]) is int
        and actuals[ordinal] == expected
        for ordinal, expected in enumerate(expected_statuses)
    ]
    challenge_match = [
        ordinal < len(served)
        and ordinal < len(returned)
        and isinstance(served[ordinal], str)
        and isinstance(returned[ordinal], str)
        and served[ordinal] == returned[ordinal]
        for ordinal in range(len(schedule))
    ]
    payloads = [
        _json_bytes(fixture_observations[label])
        if isinstance(label, str) and label in fixture_observations
        else b""
        for label in schedule
    ]
    expected_envelopes = [
        {
            "challenge": served[ordinal] if ordinal < len(served) else None,
            "payload_bytes_base64": base64.b64encode(payload).decode("ascii"),
        }
        for ordinal, payload in enumerate(payloads)
    ]
    input_mode = stat.S_IMODE(input_reference.stat().st_mode)
    expectations = {
        "normalized_input_reference": str(input_reference),
        "input_reference_has_write_bits": bool(input_mode & 0o222),
        "multiplicities": {label: schedule.count(label) for label in LABELS},
        "expected_statuses": expected_statuses,
        "verdict_match": verdict_match,
        "challenge_match": challenge_match,
        "verdict_mismatch_count": verdict_match.count(False),
        "challenge_mismatch_count": challenge_match.count(False),
        "mismatch_labels": sorted(
            {
                label
                for label, verdict, challenge in zip(
                    schedule, verdict_match, challenge_match
                )
                if isinstance(label, str) and (not verdict or not challenge)
            }
        ),
        "detail_valid": [
            ordinal < len(details) and details[ordinal] is not None
            for ordinal in range(len(schedule))
        ],
        "served_fixture_bytes_base64": expected_envelopes,
        "payload_sha256": [_sha256(payload) for payload in payloads],
        "executed": len(schedule),
        "skipped": 0,
    }
    reported_for_equality = {
        key: result.get(key) for key in DERIVED_RESULT_KEYS
    }
    reported_for_equality["served_fixture_bytes_base64"] = (
        _decoded_envelope_projection(result.get("served_fixture_bytes_base64"))
    )
    return expectations, reported_for_equality


def _reconcile_result_relation(
    table: dict[str, Any],
    result: dict[str, Any],
    fixture_observations: dict[str, dict[str, Any]],
    input_reference: Path,
) -> list[str]:
    expectations, reported_for_equality = _derived_result_expectations(
        result, fixture_observations, input_reference
    )
    schedule = result.get("schedule") if isinstance(result.get("schedule"), list) else []
    observation_count = len(schedule)
    rule_keys = DERIVED_RESULT_KEYS | CONSISTENCY_ONLY_RESULT_KEYS
    reported_keys = set(result)
    reported_without_rule = sorted(reported_keys - rule_keys)
    rules_without_reported = sorted(rule_keys - reported_keys)
    errors = [
        f"reported key has no derivation or consistency rule: {key}"
        for key in reported_without_rule
    ]
    errors.extend(
        f"result rule has no reported key: {key}" for key in rules_without_reported
    )

    per_key: list[dict[str, Any]] = []
    for key in sorted(DERIVED_RESULT_KEYS):
        expected = expectations[key]
        reported = reported_for_equality[key]
        matches = key in result and _json_values_equal(reported, expected)
        reconciliation = {
            "key": key,
            "rule_kind": "outer-derived equality",
            "match": matches,
        }
        if not matches:
            reconciliation.update({"expected": expected, "reported": reported})
        per_key.append(reconciliation)
        if key in result and not matches:
            errors.append(
                f"derived field {key} mismatch: reported {reported!r} != expected {expected!r}"
            )

    public_argv = table.get("public_cli_argv", [])
    runner_argv = result.get("runner_cli_argv", [])
    try:
        public_forwarded = public_argv[public_argv.index("--self-test") :]
        runner_start = runner_argv.index("--self-test")
        runner_end = runner_argv.index("--predicate-command-json")
        argv_match = public_forwarded == runner_argv[runner_start:runner_end]
    except (ValueError, AttributeError):
        argv_match = False

    input_mode = stat.S_IMODE(input_reference.stat().st_mode)
    predicate_command = result.get("predicate_command")
    fixture_paths = result.get("fixture_paths")
    actuals = result.get("actual_statuses")
    details = result.get("details")
    served = result.get("served_challenges")
    returned = result.get("returned_challenges")
    scratch = result.get("scratch_identities")
    scratch_removed = result.get("scratch_removed")
    predicate_stderr = result.get("predicate_stderr")
    required_transitions = {
        ("accepting", "accepting"),
        ("rejecting", "rejecting"),
        ("accepting", "rejecting"),
        ("rejecting", "accepting"),
    }
    consistency_checks: dict[str, tuple[str, bool]] = {
        "relation": (
            "fixed public runner relation name",
            result.get("relation") == "synthetic-pin-freshness-runner-observations",
        ),
        "labels": ("the two canonical labels", result.get("labels") == list(LABELS)),
        "canonical_expected_statuses": (
            "the canonical [0, 1] statuses",
            _json_values_equal(result.get("canonical_expected_statuses"), [0, 1]),
        ),
        "expected_status_by_label": (
            "the canonical status mapping",
            _json_values_equal(result.get("expected_status_by_label"), EXPECTED_STATUS),
        ),
        "predicate_command": (
            "nonempty string argv ending in --harness-predicate",
            isinstance(predicate_command, list)
            and bool(predicate_command)
            and all(isinstance(item, str) and item for item in predicate_command)
            and predicate_command[-1] == "--harness-predicate",
        ),
        "fixture_paths": (
            "exactly two nonempty labelled fixture paths",
            isinstance(fixture_paths, dict)
            and set(fixture_paths) == set(LABELS)
            and all(
                isinstance(fixture_paths[label], str) and fixture_paths[label]
                for label in LABELS
            ),
        ),
        "input_reference_mode": (
            "outer-stat mode of the read-only input reference",
            result.get("input_reference_mode") == oct(input_mode),
        ),
        "runner_cli_argv": ("byte-equal forwarded self-test argv slice", argv_match),
        "stdin_keys": (
            "the three blind protocol keys",
            result.get("stdin_keys") == list(PROTOCOL_KEYS),
        ),
        "schedule": (
            "N in 6..10, canonical labels, all four transitions",
            6 <= observation_count <= 10
            and all(label in LABELS for label in schedule)
            and set(zip(schedule, schedule[1:])) >= required_transitions,
        ),
        "actual_statuses": (
            "N integer statuses in {0, 1}",
            isinstance(actuals, list)
            and len(actuals) == observation_count
            and all(type(value) is int and value in (0, 1) for value in actuals),
        ),
        "details": (
            "N detail bodies; variant-specific contract checked separately",
            isinstance(details, list) and len(details) == observation_count,
        ),
        "served_challenges": (
            "N unique fresh lowercase 256-bit challenges excluding the reserved value",
            isinstance(served, list)
            and len(served) == observation_count
            and all(
                isinstance(value, str)
                and len(value) == 64
                and all(character in "0123456789abcdef" for character in value)
                for value in served
            )
            and len(set(served)) == observation_count
            and RESERVED_STALE_CHALLENGE not in served,
        ),
        "returned_challenges": (
            "N child-returned challenge values; variant contract checked separately",
            isinstance(returned, list) and len(returned) == observation_count,
        ),
        "scratch_identities": (
            "N unique child-reported scratch identities",
            isinstance(scratch, list)
            and len(scratch) == observation_count
            and all(isinstance(value, str) for value in scratch)
            and len(set(scratch)) == observation_count,
        ),
        "scratch_removed": (
            "N affirmative child-reported cleanup results",
            _json_values_equal(scratch_removed, [True] * observation_count),
        ),
        "predicate_stderr": (
            "N captured stderr strings",
            isinstance(predicate_stderr, list)
            and len(predicate_stderr) == observation_count
            and all(isinstance(value, str) for value in predicate_stderr),
        ),
        "predicate_executions": (
            "child-reported execution count equals N",
            result.get("predicate_executions") == observation_count,
        ),
        "overall_status": (
            "status agrees with the recomputed mismatch counts",
            result.get("overall_status")
            == (
                "mismatch"
                if expectations["verdict_mismatch_count"]
                or expectations["challenge_mismatch_count"]
                else "matched"
            ),
        ),
        "setup_errors": ("no child-reported setup errors", result.get("setup_errors") == []),
    }
    for key in sorted(CONSISTENCY_ONLY_RESULT_KEYS):
        rule, matches = consistency_checks[key]
        reconciliation = {
            "key": key,
            "rule_kind": "consistency-only",
            "rule": rule,
            "match": key in result and matches,
        }
        if key not in result or not matches:
            reconciliation["reported"] = result.get(key)
        per_key.append(reconciliation)
        if key in result and not matches:
            errors.append(f"consistency-only field {key} failed: {rule}")

    per_key.extend(
        {
            "key": key,
            "rule_kind": "uncovered reported key",
            "reported": result[key],
            "match": False,
        }
        for key in reported_without_rule
    )

    length_checks: dict[str, dict[str, Any]] = {}
    for key in PER_OBSERVATION_KEYS:
        value = result.get(key)
        reported_length = len(value) if isinstance(value, list) else None
        matches = reported_length == observation_count
        length_checks[key] = {
            "expected": observation_count,
            "reported": reported_length,
            "match": matches,
        }
        if key in result and not matches:
            errors.append(
                f"per-observation field {key} length {reported_length!r} != {observation_count}"
            )

    table["outer_expectation_record"] = {
        "derived_fields": expectations,
        "per_observation_lengths": {
            key: observation_count for key in PER_OBSERVATION_KEYS
        },
        "consistency_only_keys": sorted(CONSISTENCY_ONLY_RESULT_KEYS),
        "consistency_only_expectations": {
            "predicate_executions": observation_count,
        },
    }
    table["result_reconciliation"] = {
        "reported_keys": sorted(reported_keys),
        "rule_keys": sorted(rule_keys),
        "reported_without_rule": reported_without_rule,
        "rules_without_reported": rules_without_reported,
        "per_key": per_key,
        "per_observation_lengths": length_checks,
    }
    return errors


def _validate_table_result(
    table: dict[str, Any],
    expected_exit: int,
    expected_variant: str,
    expected_fixture: str,
    fixture_observations: dict[str, dict[str, Any]],
    input_reference: Path,
) -> list[str]:
    errors: list[str] = []
    public_exit = table["public_exit"]
    result = table.get("result")
    if public_exit != expected_exit:
        errors.append(f"public exit {public_exit} != {expected_exit}")
    if not isinstance(result, dict):
        return [*errors, "public stdout was not a JSON object"]
    schedule_value = result.get("schedule")
    schedule = schedule_value if isinstance(schedule_value, list) else []
    errors.extend(
        _reconcile_result_relation(
            table, result, fixture_observations, input_reference
        )
    )

    if expected_variant == "counting":
        errors.extend(_validate_counting_details(schedule, result.get("details")))
    else:
        errors.extend(
            _validate_byte_reading_details(
                table,
                schedule,
                result.get("details"),
                fixture_observations,
            )
        )

    verdicts = result.get("verdict_match")
    challenges = result.get("challenge_match")
    actuals = result.get("actual_statuses")
    rejecting_count = schedule.count("rejecting")
    if expected_variant == "normal" and expected_fixture == "accepting":
        if verdicts != [True] * len(schedule) or challenges != [True] * len(schedule):
            errors.append("accepting normal table did not fully match")
    elif expected_variant == "normal":
        expected_matches = [label == "accepting" for label in schedule]
        if verdicts != expected_matches:
            errors.append("rejecting normal verdict matches are not label-exact")
        if result.get("verdict_mismatch_count") != rejecting_count or result.get("mismatch_labels") != ["rejecting"]:
            errors.append("rejecting normal table mismatch was not confined to rejecting")
        if challenges != [True] * len(schedule):
            errors.append("rejecting normal table challenge mismatch")
    elif expected_variant == "counting":
        expected_matches = [label == "accepting" for label in schedule]
        if actuals != [0] * len(schedule):
            errors.append("counting predicate did not return all zero statuses")
        if verdicts != expected_matches:
            errors.append("counting verdict matches are not label-exact")
        if challenges != [True] * len(schedule):
            errors.append("counting predicate challenge mismatch")
        if result.get("verdict_mismatch_count") != rejecting_count:
            errors.append("counting rejecting observations were not all verdict-mismatched")
    else:
        if verdicts != [True] * len(schedule):
            errors.append(f"{expected_variant} changed domain verdicts")
        if challenges != [False] * len(schedule):
            errors.append(f"{expected_variant} did not refuse every challenge")
        returned = result.get("returned_challenges")
        if expected_variant == "stale-challenge" and returned != [RESERVED_STALE_CHALLENGE] * len(schedule):
            errors.append("stale challenge responses are invalid")
        if expected_variant == "absent-challenge" and returned != [None] * len(schedule):
            errors.append("absent challenge responses are invalid")
    return errors


def _run_one_public_cli(
    public_command: list[str],
    input_reference: Path,
    shape: str,
    scratch_hint: Path,
) -> dict[str, Any]:
    argv = [
        *public_command,
        "--self-test",
        shape,
        str(input_reference),
        "--scratch",
        str(scratch_hint),
        "--cases",
        "accepting,rejecting",
    ]
    completed = subprocess.run(argv, text=True, capture_output=True, check=False)
    try:
        result = json.loads(completed.stdout)
    except json.JSONDecodeError:
        result = None
    return {
        "public_cli_argv": argv,
        "public_exit": completed.returncode,
        "public_stderr": completed.stderr,
        "result": result,
    }


def _run_outer_self_test(args: argparse.Namespace) -> tuple[int, dict[str, Any]]:
    _parse_cases(args.cases)
    if args.inputs or args.bundle:
        raise SetupError("outer harness self-test takes --fixture-dir, not --inputs/--bundle")
    fixture_dir = Path(args.fixture_dir).resolve()
    accepting_path = fixture_dir / "accepting.json"
    rejecting_path = fixture_dir / "rejecting.json"
    accepting_bytes, accepting = _validate_repository_fixture(accepting_path, [0, 1])
    rejecting_bytes, rejecting = _validate_repository_fixture(rejecting_path, [0, 0])
    _validate_control_metadata(accepting)
    accepting_without_status = json.loads(json.dumps(accepting))
    rejecting_without_status = json.loads(json.dumps(rejecting))
    rejecting_without_status["observations"]["rejecting"]["status"] = 1
    if accepting_without_status != rejecting_without_status:
        raise SetupError("rejecting fixture changes more than rejecting payload status")
    fixtures = {"accepting": accepting, "rejecting": rejecting}

    python_executable, python_version = _resolved_tool("python3", sys.executable)
    node_executable, node_version = _resolved_tool("node")
    scratch_parent = Path(args.scratch).resolve().parent
    scratch_parent.mkdir(parents=True, exist_ok=True)
    outer_root = Path(tempfile.mkdtemp(prefix=".pf-outer-", dir=scratch_parent))
    input_root = Path(tempfile.mkdtemp(prefix=".pf-input-", dir=scratch_parent))
    harness_path = Path(__file__).resolve()
    resources_removed = False
    input_removed = False
    tables: list[dict[str, Any]] = []
    validation_errors: list[str] = []
    try:
        input_reference = input_root / f"{secrets.token_hex(16)}.json"
        input_reference.write_bytes(_json_bytes({"sentinel": "read-only-reference"}))
        _make_read_only(input_reference)
        input_root.chmod(stat.S_IRUSR | stat.S_IXUSR)
        public_commands = _materialize_outer_resources(
            outer_root,
            input_reference,
            harness_path,
            python_executable,
            node_executable,
            fixtures,
        )
        definitions = (
            ("normal-accepting", "normal", "accepting", 0),
            ("normal-rejecting", "normal", "rejecting", 1),
            ("scratch-counting", "counting", "accepting", 1),
            ("stale-challenge", "stale-challenge", "accepting", 1),
            ("absent-challenge", "absent-challenge", "accepting", 1),
        )
        for language in ("python", "javascript"):
            for shape in ("--inputs", "--bundle"):
                vector: list[int] = []
                for table_name, variant, fixture_name, expected_exit in definitions:
                    scratch_hint = scratch_parent / f".pf-public-{secrets.token_hex(16)}"
                    table = _run_one_public_cli(
                        public_commands[(language, table_name)],
                        input_reference,
                        shape,
                        scratch_hint,
                    )
                    table.update(
                        {
                            "language": language,
                            "input_shape": shape,
                            "table": table_name,
                            "variant": variant,
                            "repository_fixture": fixture_name,
                        }
                    )
                    vector.append(_observed_table_status(table["public_exit"]))
                    table_errors = _validate_table_result(
                        table,
                        expected_exit,
                        variant,
                        fixture_name,
                        {
                            label: fixtures[fixture_name]["observations"][label]
                            for label in LABELS
                        },
                        input_reference,
                    )
                    if table_errors:
                        validation_errors.extend(
                            f"{language}/{shape}/{table_name}: {error}" for error in table_errors
                        )
                    tables.append(table)
                if vector != EXPECTED_VECTOR:
                    validation_errors.append(
                        f"{language}/{shape} canonical vector {vector} != {EXPECTED_VECTOR}"
                    )
    finally:
        try:
            outer_root.chmod(stat.S_IRWXU)
        except OSError:
            pass
        resources_removed = _safe_remove_tree(outer_root)
        try:
            input_root.chmod(stat.S_IRWXU)
        except OSError:
            pass
        input_removed = _safe_remove_tree(input_root)

    vectors = []
    for language in ("python", "javascript"):
        for shape in ("--inputs", "--bundle"):
            selected = [
                table
                for table in tables
                if table["language"] == language and table["input_shape"] == shape
            ]
            vectors.append(
                {
                    "language": language,
                    "input_shape": shape,
                    "statuses": [_observed_table_status(table["public_exit"]) for table in selected],
                }
            )
    executed_counts = [
        table["result"].get("executed", 0) if isinstance(table.get("result"), dict) else 0
        for table in tables
    ]
    total_executed = sum(executed_counts)
    total_scheduled = sum(
        len(table["result"].get("schedule", []))
        if isinstance(table.get("result"), dict)
        and isinstance(table["result"].get("schedule"), list)
        else 0
        for table in tables
    )
    if len(tables) != 20:
        validation_errors.append(f"table count {len(tables)} != 20")
    if not 120 <= total_executed <= 200:
        validation_errors.append(f"total executed {total_executed} outside 120..200")
    if total_executed != total_scheduled:
        validation_errors.append(
            f"total executed {total_executed} != total scheduled {total_scheduled}"
        )
    if not resources_removed:
        validation_errors.append("private outer resource root cleanup failed")
    if not input_removed:
        validation_errors.append("read-only input root cleanup failed")

    result = {
        "relation": "synthetic-pin-freshness-public-cli-table-relation",
        "synthetic_runner_observations": True,
        "harness_path": str(harness_path),
        "harness_sha256": _sha256(harness_path.read_bytes()),
        "interpreters": {
            "python": {"path": python_executable, "version": python_version},
            "javascript": {"path": node_executable, "version": node_version},
        },
        "repository_fixtures": [
            {"identity": str(accepting_path), "sha256": _sha256(accepting_bytes)},
            {"identity": str(rejecting_path), "sha256": _sha256(rejecting_bytes)},
        ],
        "selection": {
            "modules": 1,
            "repository_fixture_identities": 2,
            "languages": 2,
            "input_shapes": 2,
            "tables": len(tables),
            "normal_tables": sum(table["variant"] == "normal" for table in tables),
            "counting_tables": sum(table["variant"] == "counting" for table in tables),
            "stale_challenge_tables": sum(table["variant"] == "stale-challenge" for table in tables),
            "absent_challenge_tables": sum(table["variant"] == "absent-challenge" for table in tables),
            "executed_per_table": executed_counts,
            "total_executed": total_executed,
            "distinct_labels_per_table": [
                len(set(table["result"].get("labels", [])))
                if isinstance(table.get("result"), dict)
                else 0
                for table in tables
            ],
            "skipped_per_table": [
                table["result"].get("skipped")
                if isinstance(table.get("result"), dict)
                else None
                for table in tables
            ],
        },
        "canonical_vectors": vectors,
        "tables": tables,
        "outer_resource_root_removed": resources_removed,
        "read_only_input_root_removed": input_removed,
        "validation_errors": validation_errors,
        "overall_status": "matched" if not validation_errors else "mismatch",
    }
    return (0 if not validation_errors else 1), result


def _argument_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser()
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--fixture-dir")
    parser.add_argument("--inputs")
    parser.add_argument("--bundle")
    parser.add_argument("--scratch", required=True)
    parser.add_argument("--cases", required=True)
    parser.add_argument("--predicate-command-json")
    parser.add_argument("--fixture-paths-json")
    return parser


def main() -> int:
    try:
        args = _argument_parser().parse_args()
        if not args.self_test:
            raise SetupError("only --self-test is supported")
        has_public_arguments = bool(args.predicate_command_json or args.fixture_paths_json)
        if has_public_arguments:
            if not args.predicate_command_json or not args.fixture_paths_json or args.fixture_dir:
                raise SetupError("public runner requires both JSON arguments and no --fixture-dir")
            status, result = _run_public(args)
        else:
            if not args.fixture_dir:
                raise SetupError("outer self-test requires --fixture-dir")
            status, result = _run_outer_self_test(args)
    except SetupError as exc:
        status = 2
        result = {"overall_status": "setup_error", "setup_errors": [str(exc)]}
    except Exception as exc:  # Fail loud at the executable boundary.
        status = 2
        result = {
            "overall_status": "setup_error",
            "setup_errors": [f"unexpected {type(exc).__name__}: {exc}"],
        }
    print(json.dumps(result, ensure_ascii=False, separators=(",", ":")))
    return status



if __name__ == "__main__":
    raise SystemExit(main())
