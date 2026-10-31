"""Pure handback checks with injected external observations; no process or git effects."""

import copy
import json
import unittest

import laneclaim


def observations():
    return {
        "job": "landhandover", "path": "/lanes/wt-landhandover",
        "lock_reason": "lane pid=21 job=landhandover", "head": "a" * 40,
        "clean": True, "runs": [],
        "owner": {"pid": 21, "start": "start-owner", "executable": "/bin/agent"},
        "target": {"pid": 31, "start": "start-orch", "executable": "/bin/agent"},
        "owner_ancestry": [22, 21, 1], "target_ancestry": [32, 31, 1],
        "selected_orchestrator": {"pid": 31, "start": "start-orch", "executable": "/bin/agent"},
    }


class ClaimTests(unittest.TestCase):
    def test_accepted_roundtrip(self):
        obs = observations()
        payload = laneclaim.emit(obs, now=100, until=200)
        claim = laneclaim.validate(payload, obs, now=101)
        self.assertEqual(claim["target"], obs["selected_orchestrator"])
        self.assertNotIn("approval", claim)

    def test_observation_refusals(self):
        good = observations()
        payload = laneclaim.emit(good, now=100, until=200)
        changes = {
            "job": "other", "path": "/lanes/../wt-landhandover",
            "lock_reason": "lane pid=99 job=landhandover", "head": "b" * 40,
            "clean": False, "runs": ["live"],
            "owner_ancestry": [22, 1], "target_ancestry": [32, 1],
            "selected_orchestrator": {**good["target"], "pid": 99},
        }
        for key, value in changes.items():
            with self.subTest(key=key):
                obs = copy.deepcopy(good)
                obs[key] = value
                with self.assertRaises(laneclaim.ClaimError):
                    laneclaim.validate(payload, obs, now=101)
        for key in ("owner", "target"):
            for field, value in (("pid", 99), ("start", "reused"), ("executable", "/other")):
                with self.subTest(process=key, field=field):
                    obs = copy.deepcopy(good)
                    obs[key][field] = value
                    with self.assertRaises(laneclaim.ClaimError):
                        laneclaim.validate(payload, obs, now=101)

    def test_unknown_observations_refused(self):
        good = observations()
        payload = laneclaim.emit(good, now=100, until=200)
        for key in good:
            with self.subTest(missing=key):
                obs = copy.deepcopy(good)
                del obs[key]
                with self.assertRaises(laneclaim.ClaimError):
                    laneclaim.validate(payload, obs, now=101)
        for value in (None, ["unknown"], ["dead"], {}, False):
            with self.subTest(runs=value):
                obs = {**good, "runs": value}
                with self.assertRaises(laneclaim.ClaimError):
                    laneclaim.validate(payload, obs, now=101)

    def test_stale_and_malformed(self):
        obs = observations()
        payload = laneclaim.emit(obs, now=100, until=200)
        for now in (99, 200, 201, float("nan")):
            with self.subTest(now=now), self.assertRaises(laneclaim.ClaimError):
                laneclaim.validate(payload, obs, now=now)
        for payload in ("{}", "null", "[]", "bad", '{"version":1,"version":1}'):
            with self.subTest(payload=payload), self.assertRaises(laneclaim.ClaimError):
                laneclaim.validate(payload, obs, now=101)

    def test_emission_checks_owner_and_quiescence(self):
        for key, value in (("owner_ancestry", [22, 1]), ("clean", False), ("runs", None)):
            with self.subTest(key=key), self.assertRaises(laneclaim.ClaimError):
                laneclaim.emit({**observations(), key: value}, now=100, until=200)

    def test_schema_and_identity_malformed(self):
        obs = observations()
        payload = laneclaim.emit(obs, now=100, until=200)
        changes = {"version": True, "issued": True, "until": 100,
                   "owner": {"pid": True, "start": "s", "executable": "/bin/a"},
                   "target": {"pid": 31, "start": "", "executable": "/bin/a"},
                   "approval": True}
        for key, value in changes.items():
            with self.subTest(field=key), self.assertRaises(laneclaim.ClaimError):
                claim = json.loads(payload)
                claim[key] = value
                laneclaim.validate(json.dumps(claim), obs, now=101)
        for key, value in (("path", "/lanes/wt-other"), ("head", "invalid"),
                           ("owner_ancestry", [True, 21]), ("target_ancestry", [31, 31]),
                           ("clean", 1)):
            with self.subTest(observation=key), self.assertRaises(laneclaim.ClaimError):
                laneclaim.emit({**obs, key: value}, now=100, until=200)

    def test_session_label_cannot_select_target(self):
        obs = observations()
        payload = laneclaim.emit(obs, now=100, until=200)
        claim = json.loads(payload)
        claim["target"] = {"session": "orch"}
        with self.assertRaises(laneclaim.ClaimError):
            laneclaim.validate(json.dumps(claim), obs, now=101)


if __name__ == "__main__":
    unittest.main()
