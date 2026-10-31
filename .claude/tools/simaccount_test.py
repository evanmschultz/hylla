"""Simulator lifetime accounting against the real queue and external Xcode boundary."""
import json
import os
import tempfile
import unittest
from unittest.mock import patch

import lanes
import lanetest
import reap


class Accounting(unittest.TestCase):
    def setUp(self):
        import lanes_test as existing
        import devices
        fake = existing.FakeXcode("/fixture")
        external = patch.object(devices, "_run", side_effect=lambda argv, runner=None:
                                (0, "", "") if argv == [lanetest.PS, "-Ao", "pid=,args="]
                                else runner(argv) if runner else fake(argv))
        external.start()
        self.addCleanup(external.stop)
        self.box = tempfile.TemporaryDirectory(dir="/private/tmp", prefix="simaccount-")
        self.addCleanup(self.box.cleanup)
        self.root = os.path.join(self.box.name, "scratch")
        os.mkdir(self.root)
        self.env = patch.dict(os.environ, {reap.CONFINE_VAR: self.box.name,
                                          reap.SCRATCH_VAR: self.root})
        self.env.start()
        os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
        self.addCleanup(self.env.stop)
        reap.init_root(self.root, repo="/nonexistent")
        self.path, _ = lanetest.ensure("proof", self.root)
        self.keeper = {"pid": 4242, "start": "minted", "comm": "/keeper", "role": "keeper"}
        with open(os.path.join(self.path, lanetest.PIDS), "w") as target:
            json.dump([self.keeper], target)
        self.device = {"name": "cas-sim-proof-4242", "udid": "MINTED", "state": "Booted"}

    def reserve(self):
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")):
            lanes.sim_reserve("proof", 4242, self.root)
        with patch("devices.list_devices", return_value=[self.device]):
            lanes.sim_bind("proof", 4242, "MINTED", self.root)

    def read(self):
        with lanes.queue_state(self.root) as state:
            return json.loads(json.dumps(state))

    def test_launch_exit_and_keeper_death_keep_one_slot(self):
        self.reserve()
        with patch.object(lanetest, "identity", return_value=None):
            with lanes.queue_state(self.root) as state:
                lanes.queue_prune(state, self.root, waiters=False)
                self.assertEqual(lanes.queue_occupancy(state), (1, 1))
                self.assertEqual(lanes.queue_occupancy(state, "proof"), (1, 1))
                self.assertEqual(lanes.queue_occupancy(state, "other"), (2, 2))

    def test_launch_admission_is_not_double_counted(self):
        self.reserve()
        state = self.read()
        state["holders"] = [{"job": "proof"}]
        self.assertEqual(lanes.queue_occupancy(state), (1, 1))
        self.assertEqual(lanes.queue_occupancy(state, "proof"), (2, 2))
        state["holders"].append({"job": "other"})
        self.assertEqual(lanes.queue_occupancy(state), (2, 2))

    def test_bind_rejects_foreign_udid_and_keeps_reservation(self):
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")):
            lanes.sim_reserve("proof", 4242, self.root)
        with patch("devices.list_devices", return_value=[{**self.device, "name": "developer"}]):
            with self.assertRaisesRegex(lanes.LaneError, "ownership"):
                lanes.sim_bind("proof", 4242, "MINTED", self.root)
        self.assertEqual(self.read()["simulators"][0]["udid"], "MINTED")
        self.assertFalse(lanes.sim_owned("proof", {**self.device, "name": "developer"}, self.root))

    def seed_bind_claims(self, reverse=False):
        records = [
            {"job": "proof", "pid": 4242, "identity": ["minted", "/keeper"],
             "udid": "MINTED", "booting": True},
            {"job": "other", "pid": 4343, "identity": ["other", "/keeper"],
             "udid": None, "booting": True},
        ]
        if reverse:
            records.reverse()
        with lanes.queue_state(self.root) as state:
            state.update(schema=2, simulator_weight=1, simulators=records)
            state["settings"]["slots"] = 2
            lanes.validate_queue_state(state, os.path.join(self.root, lanes.QUEUE_STATE))
        return json.loads(json.dumps(state))

    def queue_bytes(self):
        with open(os.path.join(self.root, lanes.QUEUE_STATE), "rb") as source:
            return source.read()

    def duplicate_bind_claim(self, reverse=False, listing_agrees_with_claimant=False):
        before = self.seed_bind_claims(reverse)
        raw_before = self.queue_bytes()
        listed = dict(self.device)
        if listing_agrees_with_claimant:
            listed["name"] = "cas-sim-other-4343"
        refusal = None
        with patch("devices.list_devices", return_value=[listed]):
            try:
                lanes.sim_bind("other", 4343, "MINTED", self.root)
            except lanes.LaneError as error:
                refusal = error
        # A name refusal must not mask a duplicate claim already written to disk.
        self.assertEqual(self.queue_bytes(), raw_before,
                         "duplicate binding changed the persisted queue")
        after = self.read()
        self.assertEqual(after, before)
        self.assertIsNone(next(rec for rec in after["simulators"]
                               if rec["job"] == "other")["udid"])
        self.assertIsNotNone(refusal, "duplicate UDID binding was accepted")
        self.assertRegex(str(refusal), "duplicate")

    def test_bind_duplicate_udid_preserves_queue(self):
        self.duplicate_bind_claim()

    def test_bind_duplicate_udid_preserves_queue_reversed(self):
        self.duplicate_bind_claim(reverse=True)

    def test_bind_duplicate_udid_rejects_matching_claimant_listing(self):
        self.duplicate_bind_claim(listing_agrees_with_claimant=True)

    def test_bind_duplicate_udid_rejects_matching_claimant_listing_reversed(self):
        self.duplicate_bind_claim(reverse=True, listing_agrees_with_claimant=True)

    def test_bind_fresh_udid_changes_only_claimant(self):
        for reverse in (False, True):
            with self.subTest(reverse=reverse):
                expected = self.seed_bind_claims(reverse)
                listed = {"name": "cas-sim-other-4343", "udid": "FRESH", "state": "Booted"}
                with patch("devices.list_devices", return_value=[self.device, listed]):
                    lanes.sim_bind("other", 4343, "FRESH", self.root)
                next(rec for rec in expected["simulators"]
                     if rec["job"] == "other")["udid"] = "FRESH"
                self.assertEqual(self.read(), expected)

    def test_shutdown_between_bind_and_boot_cannot_free_reservation(self):
        import fcntl
        self.reserve()
        with open(os.path.join(self.root, lanes.SIM_BOOT_LOCK), "a+") as boot:
            fcntl.flock(boot, fcntl.LOCK_EX)
            with patch("devices.list_devices", return_value=[{**self.device, "state": "Shutdown"}]):
                lanes.sim_reconcile(self.root)
            self.assertEqual(len(self.read()["simulators"]), 1)
        with patch("devices.list_devices", return_value=[{**self.device, "state": "Shutdown"}]):
            lanes.sim_reconcile(self.root)
        self.assertEqual(self.read()["simulators"], [])

    def uncertain(self):
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")):
            lanes.sim_reserve("proof", 4242, self.root)

    def test_missing_no_device_clears_under_boot_lock_and_allows_relaunch(self):
        import fcntl
        self.uncertain()
        def listing(_runner):
            with open(os.path.join(self.root, lanes.SIM_BOOT_LOCK), "a+") as boot:
                with self.assertRaises(BlockingIOError):
                    fcntl.flock(boot, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return []
        with patch("devices.list_devices", side_effect=listing):
            lanes.sim_reconcile(self.root)
        self.assertEqual(self.read()["simulators"], [])
        self.uncertain()
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))

    def test_uncertain_device_does_not_block_unrelated_admission(self):
        import devices
        import sys
        self.uncertain()
        with lanes.queue_state(self.root) as state:
            state["settings"].update(slots=2)
        payload = json.dumps({"devices": {"rt": [self.device]}})
        with patch.object(devices, "_run", return_value=(0, payload, "")), \
                patch.object(lanes, "queue_cwd", return_value=self.root), \
                patch.object(lanetest, "identity", return_value=("run", "/python")), \
                patch.object(lanetest, "lease_holders", return_value=[]):
            result = lanes.queued_run("unrelated", [sys.executable, "-c", "pass"],
                root=self.root, main=True, load=lambda: (0, 0, 0), cores=8,
                environ={"PATH": os.environ["PATH"]}, out=lambda _: None, procs=lambda _: 1)
        self.assertEqual(result, 0)
        self.assertIsNone(self.read()["simulators"][0]["udid"])
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))

    def test_owner_launch_refuses_uncertain_device_before_starting(self):
        import lanes_test as existing
        self.uncertain()
        fake = existing.FakeXcode("/fixture", devices=[self.device])
        with self.assertRaisesRegex(lanes.LaneError, "ownership verification"):
            lanes.sim_run("proof", "/fixture/App.app", "app.fixture", "iPhone 17", "rt",
                          300, root=self.root, runner=fake)
        self.assertFalse(existing.creates(fake))
        self.assertIsNone(self.read()["simulators"][0]["udid"])

    def test_missing_matching_device_is_loud_and_never_adopted(self):
        self.uncertain()
        with patch("devices.list_devices", return_value=[self.device]):
            lanes.sim_reconcile(self.root)
            with self.assertRaisesRegex(lanes.LaneError, "ownership verification"):
                lanes.sim_reconcile(self.root, job="proof")
        self.assertIsNone(self.read()["simulators"][0]["udid"])
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))

    def test_missing_malformed_or_partial_listing_keeps_reservation(self):
        import devices
        self.uncertain()
        for payload in ('{', '{"devices":[]}', '{"devices":{"rt":[{}]}}',
                        json.dumps({"devices": {"rt": [self.device, {}]}})):
            with self.assertRaises(devices.DeviceError):
                lanes.sim_reconcile(self.root, runner=lambda _: (0, payload, ""))
            self.assertIsNone(self.read()["simulators"][0]["udid"])

    def test_explicit_recovery_requires_independent_declared_ownership_verification(self):
        import devices
        self.uncertain()
        calls = []
        def runner(argv):
            calls.append(argv)
            self.assertEqual(argv, ["xcrun", "simctl", "list", "devices", "--json"])
            return 0, json.dumps({"devices": {"rt": [self.device,
                {**self.device, "name": "developer", "udid": "FOREIGN"}]}}), ""
        for udid, verifier in (("MINTED", None), ("MINTED", lambda *_: False),
                               ("FOREIGN", lambda *_: True),
                               ("ABSENT", lambda *_: True)):
            with self.assertRaisesRegex(lanes.LaneError, "ownership"):
                lanes.sim_recover("proof", 4242, udid, self.root,
                                  verify_ownership=verifier, runner=runner)
            self.assertIsNone(self.read()["simulators"][0]["udid"])
        checked = []
        def verify(record, device):
            checked.append((record, device))
            return record["identity"] == ["minted", "/keeper"] and device["udid"] == "MINTED"
        lanes.sim_recover("proof", 4242, "MINTED", self.root,
                          verify_ownership=verify, runner=runner)
        self.assertEqual(len(checked), 1)
        self.assertEqual(self.read()["simulators"][0]["udid"], "MINTED")
        self.assertTrue(lanes.sim_owned("proof", self.device, self.root))
        self.assertTrue(calls)

    def test_recovery_wrong_keeper_evidence_keeps_reservation(self):
        self.uncertain()
        with open(os.path.join(self.path, lanetest.PIDS), "w") as target:
            json.dump([{**self.keeper, "start": "reused"}], target)
        with patch("devices.list_devices", return_value=[self.device]):
            with self.assertRaisesRegex(lanes.LaneError, "ownership"):
                lanes.sim_recover("proof", 4242, "MINTED", self.root,
                                  verify_ownership=lambda *_: True)
        self.assertIsNone(self.read()["simulators"][0]["udid"])

    def recover_cli(self, answer=None, job="proof", udid="MINTED"):
        from contextlib import redirect_stdout
        import io
        with patch.object(reap, "_root", return_value=self.root), \
                patch("builtins.input", side_effect=answer or (lambda _: "no")), \
                redirect_stdout(io.StringIO()):
            return lanes.main(["sim-recover", job, "--udid", udid])

    def confirmation(self, _prompt):
        return 'confirm mint proof 4242 MINTED ["minted", "/keeper"]'

    def test_recovery_cli_exact_control_records_attestation_and_keeps_booted_slot(self):
        self.uncertain()
        with patch("devices.list_devices", return_value=[self.device]):
            self.assertEqual(self.recover_cli(self.confirmation), 0)
        self.assertEqual(self.read()["simulators"][0]["udid"], "MINTED")
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))
        with open(os.path.join(self.path, "sim-recovery.jsonl")) as source:
            record = json.loads(source.read())
        self.assertEqual(record["reservation"]["identity"], ["minted", "/keeper"])
        self.assertEqual(record["udid"], "MINTED")
        self.assertEqual(record["confirmation"], self.confirmation(None))

    def test_recovery_cli_refuses_wrong_udid_name_job_and_confirmation(self):
        self.uncertain()
        cases = [(self.device, "proof", "ABSENT", self.confirmation),
                 ({**self.device, "name": "developer"}, "proof", "MINTED", self.confirmation),
                 (self.device, "other", "MINTED", self.confirmation),
                 (self.device, "proof", "MINTED", lambda _: "no")]
        for device, job, udid, answer in cases:
            with self.subTest(job=job, udid=udid, name=device["name"]), \
                    patch("devices.list_devices", return_value=[device]):
                with self.assertRaises(lanes.LaneError):
                    self.recover_cli(answer, job, udid)
            self.assertIsNone(self.read()["simulators"][0]["udid"])

    def test_recovery_cli_refuses_reservation_changed_during_confirmation(self):
        self.uncertain()
        def change(prompt):
            with lanes.queue_state(self.root) as state:
                state["simulators"][0]["identity"][0] = "changed"
            return self.confirmation(prompt)
        with patch("devices.list_devices", return_value=[self.device]):
            with self.assertRaisesRegex(lanes.LaneError, "changed"):
                self.recover_cli(change)
        self.assertIsNone(self.read()["simulators"][0]["udid"])

    def test_recovery_cli_refuses_wrong_keeper_and_testdir_provenance(self):
        self.uncertain()
        with open(os.path.join(self.path, lanetest.PIDS), "w") as target:
            json.dump([{**self.keeper, "start": "reused"}], target)
        with patch("devices.list_devices", return_value=[self.device]):
            with self.assertRaisesRegex(lanes.LaneError, "keeper"):
                self.recover_cli(self.confirmation)
        with open(os.path.join(self.path, lanetest.MARKER), "w") as target:
            target.write("other\n")
        with patch("devices.list_devices", return_value=[self.device]):
            with self.assertRaisesRegex(lanes.LaneError, "identity"):
                self.recover_cli(self.confirmation)
        self.assertIsNone(self.read()["simulators"][0]["udid"])

    def test_recovery_cli_real_listing_boundary_has_no_device_mutation(self):
        import devices
        self.uncertain()
        calls = []
        def external(argv, runner=None):
            calls.append(argv)
            self.assertEqual(argv, ["xcrun", "simctl", "list", "devices", "--json"])
            return 0, json.dumps({"devices": {"rt": [self.device]}}), ""
        with patch.object(devices, "_run", side_effect=external):
            self.assertEqual(self.recover_cli(self.confirmation), 0)
        self.assertEqual(len(calls), 1)
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))

    def test_unknown_bound_device_state_keeps_slot(self):
        self.reserve()
        with patch("devices.list_devices", return_value=[{**self.device, "state": ""}]):
            lanes.sim_reconcile(self.root)
        self.assertEqual(len(self.read()["simulators"]), 1)

    def test_reservation_shares_its_admitted_launch_slot(self):
        lanes.show_queue(self.root, {"simulator_weight": 1}, out=lambda _: None)
        slot = lanes.queue_slot(self.root, 0)
        self.addCleanup(lambda: slot.close() if not slot.closed else None)
        with lanes.queue_state(self.root) as state:
            state["settings"]["slots"] = 1
            state["holders"].append({"pid": 9, "identity": ["launch", "/python"],
                "job": "proof", "token": "held", "slot": 0})
        self.reserve()
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))
        slot.close()
        with lanes.queue_state(self.root) as state:
            lanes.queue_prune(state, self.root, waiters=False)
            self.assertEqual(lanes.queue_occupancy(state), (1, 1))

    def test_reservation_cannot_exceed_slots(self):
        slot = lanes.queue_slot(self.root, 0)
        self.addCleanup(lambda: slot.close() if not slot.closed else None)
        with lanes.queue_state(self.root) as state:
            state["settings"]["slots"] = 1
            state["holders"].append({"pid": 9, "identity": ["other", "/other"],
                "job": "other", "token": "held", "slot": 0})
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")):
            with self.assertRaisesRegex(lanes.LaneError, "slot"):
                lanes.sim_reserve("proof", 4242, self.root)
        self.assertEqual(self.read().get("simulators", []), [])

    def test_external_listing_rejects_partial_or_duplicate_identity(self):
        import devices
        for data in ({"devices": []}, {"devices": {"rt": [{}]}},
                     {"devices": {"rt": [self.device, self.device]}}):
            with self.assertRaises(devices.DeviceError):
                devices.list_devices(lambda _: (0, json.dumps(data), ""))

    def test_new_reservation_during_listing_is_not_removed(self):
        self.reserve()
        def listing(_runner):
            with lanes.queue_state(self.root) as state:
                state["simulators"].append({"job": "other", "pid": 5555,
                    "identity": ["new", "/keeper"], "udid": "NEW", "booting": False})
            return [self.device]
        with patch("devices.list_devices", side_effect=listing):
            lanes.sim_reconcile(self.root)
        self.assertEqual({s["udid"] for s in self.read()["simulators"]}, {"MINTED", "NEW"})

    def test_invalid_listing_never_frees_accounting(self):
        import devices
        self.reserve()
        with patch.object(devices, "list_devices", side_effect=devices.DeviceError("bad listing")):
            with self.assertRaises(devices.DeviceError):
                lanes.sim_reconcile(self.root)
        self.assertEqual(len(self.read()["simulators"]), 1)

    def test_old_reader_refuses_active_simulator_schema(self):
        import subprocess
        self.reserve()
        result = subprocess.run(["git", "-C", os.path.dirname(lanes.__file__), "show",
            "88ac2955a:.claude/tools/lanes.py"], check=True, capture_output=True, text=True)
        namespace = {"__name__": "legacy_sim_probe", "__file__": lanes.__file__}
        exec(compile(result.stdout, "legacy_lanes.py", "exec"), namespace)
        with self.assertRaisesRegex(namespace["LaneError"], "invalid run queue state"):
            with namespace["queue_state"](self.root):
                self.fail("legacy runner ignored simulator occupancy")

    def test_duplicate_and_reused_pid_refused(self):
        self.reserve()
        with self.assertRaisesRegex(lanes.LaneError, "already"):
            lanes.sim_reserve("proof", 4242, self.root)
        with patch("devices.list_devices", return_value=[]):
            lanes.sim_reconcile(self.root)
        with patch.object(lanetest, "identity", return_value=("reused", "/foreign")):
            with self.assertRaisesRegex(lanes.LaneError, "keeper"):
                lanes.sim_reserve("proof", 4242, self.root)

    def test_lane_sim_requires_bound_udid_in_current_schema(self):
        self.reserve()
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")), \
                patch("devices.list_devices", return_value=[self.device]):
            self.assertEqual(lanes.lane_sim("proof", self.root)["udid"], "MINTED")
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")), \
                patch("devices.list_devices", return_value=[{**self.device, "udid": "FOREIGN"}]):
            with self.assertRaises(lanes.PairRefused):
                lanes.lane_sim("proof", self.root, udid="FOREIGN")

    def test_foreign_same_name_is_not_a_bound_device(self):
        self.reserve()
        foreign = {**self.device, "udid": "FOREIGN"}
        self.assertFalse(lanes.sim_owned("proof", foreign, self.root))
        self.assertTrue(lanes.sim_owned("proof", self.device, self.root))
        self.assertFalse(lanes.sim_owned("proof", {**self.device, "name": "developer"}, self.root))

    def test_failed_cleanup_retains_record_confirmed_shutdown_removes_only_it(self):
        self.reserve()
        with patch("devices.list_devices", return_value=[self.device]):
            lanes.sim_reconcile(self.root)
        self.assertEqual(len(self.read()["simulators"]), 1)
        with patch("devices.list_devices", return_value=[{**self.device, "state": "Shutdown"}]):
            lanes.sim_reconcile(self.root)
        self.assertEqual(self.read()["simulators"], [])

    def test_weight_public_declaration_and_busy_refusal(self):
        lines = []
        lanes.show_queue(self.root, {"simulator_weight": 3}, out=lines.append)
        self.assertTrue(any("old runners refuse" in line for line in lines))
        self.assertEqual(self.read()["simulator_weight"], 3)
        self.reserve()
        with self.assertRaisesRegex(lanes.LaneError, "idle"):
            lanes.show_queue(self.root, {"simulator_weight": 2}, out=lambda _: None)
        for value in (True, 0, -1, "3", 1.5):
            with self.assertRaises(lanes.LaneError):
                lanes.show_queue(self.root, {"simulator_weight": value}, out=lambda _: None)

    def test_release_reconciliation_does_not_remove_another_jobs_record(self):
        self.reserve()
        with lanes.queue_state(self.root) as state:
            state["simulators"].append({"job": "other", "pid": 5555,
                "identity": ["new", "/keeper"], "udid": "OTHER", "booting": False})
        with patch("devices.list_devices", return_value=[]):
            lanes.sim_reconcile(self.root, job="proof")
        self.assertEqual([s["job"] for s in self.read()["simulators"]], ["other"])

    def test_declared_weight_and_invalid_data(self):
        self.reserve()
        with lanes.queue_state(self.root) as state:
            state["simulator_weight"] = 3
        self.assertEqual(lanes.queue_occupancy(self.read(), "proof"), (1, 3))
        with lanes.queue_state(self.root) as state:
            state["simulator_weight"] = True
        with self.assertRaisesRegex(lanes.LaneError, "weight"):
            self.read()

    def test_same_job_queue_proof_runs_with_one_slot_and_declared_weight(self):
        import sys
        self.reserve()
        with lanes.queue_state(self.root) as state:
            state["settings"].update(slots=1, wait_s=0.2, poll_s=0.01)
            state["simulator_weight"] = 2
            state["waiters"].append({"pid": 77, "identity": ["proof", "/python"],
                "job": "other", "token": "priority-v1:older"})
        with patch.object(lanes, "queue_cwd", return_value=self.root), \
                patch.object(lanetest, "identity", return_value=("proof", "/python")), \
                patch.object(lanes, "record_slot_command"), \
                patch.object(lanes, "end_leftovers"), \
                patch.object(lanes, "sim_reconcile"):
            result = lanes.queued_run("proof", [sys.executable, "-c", "pass"],
                root=self.root, load=lambda: (0, 0, 0), cores=8, main=True,
                environ={"PATH": os.environ["PATH"]}, out=lambda _: None,
                procs=lambda _: 1)
        self.assertEqual(result, 0)
        with lanes.queue_history(self.root) as history:
            self.assertEqual(history["rows"][-1]["budget"], 4)
        self.assertEqual(len(self.read()["simulators"]), 1)

    def busy_legacy(self, slots=3):
        identities = {4242: ("minted", "/keeper"), 71: ("launch-a", "/python"),
                      72: ("launch-b", "/python"), 77: ("wait-a", "/python"),
                      78: ("wait-b", "/python")}
        identity = patch.object(lanetest, "identity", side_effect=identities.get)
        identity.start()
        self.addCleanup(identity.stop)
        import subprocess
        lsof = patch.object(lanetest, "lsof_run", return_value=(
            subprocess.CompletedProcess([lanetest.LSOF], 0, "71\n72\n", ""), None))
        lsof.start()
        self.addCleanup(lsof.stop)
        for slot in (0, 1):
            lease = lanes.queue_slot(self.root, slot)
            self.assertIsNotNone(lease)
            self.addCleanup(lease.close)
        with lanes.queue_state(self.root) as state:
            state["settings"].update(slots=slots, load_limit=108, wait_s=23, poll_s=0.25)
            state["holders"] = [
                {"pid": 71, "identity": list(identities[71]), "job": "proof",
                 "token": "held-a", "slot": 0},
                {"pid": 72, "identity": list(identities[72]), "job": "held-other",
                 "token": "held-b", "slot": 1}]
            state["waiters"] = [
                {"pid": 77, "identity": list(identities[77]), "job": "wait-first",
                 "token": "legacy-first"},
                {"pid": 78, "identity": list(identities[78]), "job": "wait-second",
                 "token": "priority-v1:second"}]
            lanes.write_queue_policy(self.root, {
                "priorities": {"wait-first": -2, "wait-second": 9}, "no_deadline": True})
        with open(os.path.join(self.root, lanes.QUEUE_BUDGET), "w") as target:
            json.dump({"budget_capacity": 8}, target)
        before = self.read()
        self.assertEqual(set(before), {"settings", "holders", "waiters"})
        self.assertEqual(lanes.queue_occupancy(before), (2, 2))
        return before

    def queue_bytes(self):
        result = {}
        for name in (lanes.QUEUE_STATE, lanes.QUEUE_POLICY, lanes.QUEUE_BUDGET):
            with open(os.path.join(self.root, name), "rb") as source:
                result[name] = source.read()
        return result

    def assert_busy_preserved(self, before, sidecars):
        after = self.read()
        for key in ("settings", "holders", "waiters"):
            self.assertEqual(after[key], before[key], key)
        self.assertEqual([w["token"] for w in lanes.queue_order(after, lanes.queue_policy(self.root))],
                         ["legacy-first", "priority-v1:second"])
        self.assertEqual(lanes.budget_capacity(self.root), 8)
        for name in (lanes.QUEUE_POLICY, lanes.QUEUE_BUDGET):
            with open(os.path.join(self.root, name), "rb") as source:
                self.assertEqual(source.read(), sidecars[name], name)
        return after

    def empty_listing_under_queue_lock(self, argv, runner=None):
        import fcntl
        self.assertEqual(argv, ["xcrun", "simctl", "list", "devices", "--json"])
        with open(os.path.join(self.root, lanes.QUEUE_LOCK), "a+") as lock:
            with self.assertRaises(BlockingIOError):
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return 0, '{"devices":{}}', ""

    def test_busy_legacy_default_declaration_adds_only_three_fields(self):
        import devices
        before = self.busy_legacy()
        sidecars = self.queue_bytes()
        lines = []
        with patch.object(devices, "_run", side_effect=self.empty_listing_under_queue_lock) as listing:
            lanes.show_queue(self.root, {"simulator_weight": 1}, out=lines.append)
        self.assertEqual(listing.call_count, 1)
        after = self.assert_busy_preserved(before, sidecars)
        self.assertEqual(after, {**before, "schema": 2, "simulators": [], "simulator_weight": 1})
        self.assertEqual(lanes.queue_occupancy(after), (2, 2))
        self.assertTrue(any("old runners refuse" in line for line in lines), lines)

    def test_migration_accepts_active_legacy_waiters_and_shares_first_reservation(self):
        import devices
        before = self.busy_legacy(slots=2)
        sidecars = self.queue_bytes()
        with patch.object(devices, "_run", side_effect=self.empty_listing_under_queue_lock) as listing:
            lanes.sim_reserve("proof", 4242, self.root)
        self.assertEqual(listing.call_count, 1)
        after = self.assert_busy_preserved(before, sidecars)
        self.assertEqual(after, {**before, "schema": 2, "simulator_weight": 1,
            "simulators": [{"job": "proof", "pid": 4242, "identity": ["minted", "/keeper"],
                            "udid": None, "booting": True}]})
        self.assertEqual(lanes.queue_occupancy(after), (2, 2))
        self.assertEqual(lanes.run_budget(lanes.queue_occupancy(after)[1],
                                         capacity=lanes.budget_capacity(self.root)), 4)
        self.assertEqual(lanes.queue_occupancy(after, "unrelated"), (3, 3))

    def test_busy_legacy_unrelated_reservation_uses_only_available_slot(self):
        import devices
        before = self.busy_legacy()
        sidecars = self.queue_bytes()
        path, _ = lanetest.ensure("unrelated", self.root)
        with open(os.path.join(path, lanetest.PIDS), "w") as target:
            json.dump([self.keeper], target)
        with patch.object(devices, "_run", side_effect=self.empty_listing_under_queue_lock):
            lanes.sim_reserve("unrelated", 4242, self.root)
        after = self.assert_busy_preserved(before, sidecars)
        self.assertEqual(after, {**before, "schema": 2, "simulator_weight": 1,
            "simulators": [{"job": "unrelated", "pid": 4242, "identity": ["minted", "/keeper"],
                            "udid": None, "booting": True}]})
        self.assertEqual(lanes.queue_occupancy(after), (3, 3))
        self.assertEqual(lanes.run_budget(lanes.queue_occupancy(after)[1],
                                         capacity=lanes.budget_capacity(self.root)), 2)
        path, _ = lanetest.ensure("overflow", self.root)
        with open(os.path.join(path, lanetest.PIDS), "w") as target:
            json.dump([self.keeper], target)
        full = self.queue_bytes()
        with self.assertRaisesRegex(lanes.LaneError, "no queue slot"):
            lanes.sim_reserve("overflow", 4242, self.root)
        self.assertEqual(self.queue_bytes(), full)

    def test_busy_legacy_full_reservation_refusal_keeps_raw_bytes(self):
        before = self.busy_legacy(slots=2)
        path, _ = lanetest.ensure("unrelated", self.root)
        with open(os.path.join(path, lanetest.PIDS), "w") as target:
            json.dump([self.keeper], target)
        raw = self.queue_bytes()
        with self.assertRaisesRegex(lanes.LaneError, "no queue slot"):
            lanes.sim_reserve("unrelated", 4242, self.root)
        self.assertEqual(self.queue_bytes(), raw)
        self.assertEqual(self.read(), before)

    def test_busy_nondefault_declaration_and_v2_weight_changes_keep_raw_bytes(self):
        self.busy_legacy()
        raw = self.queue_bytes()
        with self.assertRaisesRegex(lanes.LaneError, "idle"):
            lanes.show_queue(self.root, {"simulator_weight": 2}, out=lambda _: None)
        self.assertEqual(self.queue_bytes(), raw)
        with lanes.queue_state(self.root) as state:
            lanes.simulator_schema(state, root=self.root,
                runner=lambda _: (0, '{"devices":{}}', ""))
        for weight in (1, 2):
            with self.subTest(weight=weight):
                raw = self.queue_bytes()
                with self.assertRaisesRegex(lanes.LaneError, "idle"):
                    lanes.show_queue(self.root, {"simulator_weight": weight}, out=lambda _: None)
                self.assertEqual(self.queue_bytes(), raw)

    def test_busy_migration_preflight_refuses_partial_listing_and_owned_device_atomically(self):
        import devices
        self.busy_legacy()
        baseline = self.queue_bytes()
        payloads = ('{', '{"devices":[]}',
                    json.dumps({"devices": {"rt": [self.device, {}]}}),
                    json.dumps({"devices": {"rt": [self.device]}}))
        for operation in ("declare", "reserve"):
            for payload in payloads:
                with self.subTest(operation=operation, payload=payload):
                    # A failing subcase must not feed its partial migration to the next probe.
                    for name, content in baseline.items():
                        with open(os.path.join(self.root, name), "wb") as target:
                            target.write(content)
                    with lanes.queue_state(self.root) as state:
                        lanes.validate_queue_state(state, os.path.join(self.root, lanes.QUEUE_STATE))
                    raw = self.queue_bytes()
                    error = lanes.LaneError if payload == payloads[-1] else devices.DeviceError
                    message = "legacy.*release" if error is lanes.LaneError else ".+"
                    with patch.object(devices, "_run", return_value=(0, payload, "")) as listing:
                        with self.assertRaisesRegex(error, message):
                            if operation == "declare":
                                lanes.show_queue(self.root, {"simulator_weight": 1}, out=lambda _: None)
                            else:
                                lanes.sim_reserve("proof", 4242, self.root)
                    self.assertEqual(listing.call_count, 1)
                    self.assertEqual(self.queue_bytes(), raw)

    def test_busy_migration_validates_full_legacy_state_before_publication(self):
        self.busy_legacy()
        valid = self.queue_bytes()
        for operation in ("declare", "reserve"):
            for kind in ("settings", "holders", "waiters"):
                with self.subTest(operation=operation, kind=kind):
                    state = json.loads(valid[lanes.QUEUE_STATE])
                    if kind == "settings":
                        state[kind]["slots"] = True
                    else:
                        state[kind][-1]["identity"] = ["partial"]
                    with open(os.path.join(self.root, lanes.QUEUE_STATE), "w") as target:
                        json.dump(state, target)
                    raw = self.queue_bytes()
                    with self.assertRaises(lanes.LaneError):
                        if operation == "declare":
                            lanes.show_queue(self.root, {"simulator_weight": 1}, out=lambda _: None)
                        else:
                            lanes.sim_reserve("proof", 4242, self.root)
                    self.assertEqual(self.queue_bytes(), raw)

    def test_migration_refuses_owned_legacy_booted_device_before_upgrade(self):
        import devices
        import lanes_test as existing
        fake = existing.FakeXcode("/fixture", devices=[self.device])
        for migrate in (lambda: lanes.show_queue(self.root, {"simulator_weight": 1},
                                                 out=lambda _: None),
                        lambda: lanes.sim_reserve("proof", 4242, self.root)):
            with patch.object(devices, "_run", side_effect=lambda argv, runner=None: fake(argv)), \
                    patch.object(lanetest, "identity", return_value=("minted", "/keeper")):
                with self.assertRaisesRegex(lanes.LaneError, "legacy.*release"):
                    migrate()
            self.assertNotIn("schema", self.read())
        with patch.object(lanetest, "identity", return_value=None), \
                patch.object(devices, "alive", return_value=False):
            report = lanetest.release("proof", self.root, sim_runner=fake,
                                      lsof=lambda: "p1\nfcwd\nn/nowhere\n")
        self.assertFalse(report["failed"], report)
        self.assertNotIn("MINTED", fake.devices)

    def test_migration_rejects_incomplete_listing_without_upgrade(self):
        import devices
        for payload in ('{"devices":[]}', '{"devices":{"rt":[{}]}}',
                        json.dumps({"devices": {"rt": [self.device, self.device]}})):
            with patch.object(devices, "_run", return_value=(0, payload, "")):
                with self.assertRaises(devices.DeviceError):
                    lanes.show_queue(self.root, {"simulator_weight": 1}, out=lambda _: None)
            self.assertNotIn("schema", self.read())

    def test_legacy_release_keeps_name_only_device(self):
        import devices
        import lanes_test as existing
        foreign = {**self.device, "name": "cas-sim-proof-9999", "udid": "FOREIGN"}
        fake = existing.FakeXcode("/fixture", devices=[self.device, foreign])
        with patch.object(lanetest, "identity", return_value=None), \
                patch.object(devices, "alive", return_value=False):
            report = lanetest.release("proof", self.root, sim_runner=fake,
                                      lsof=lambda: "p1\nfcwd\nn/nowhere\n")
        self.assertFalse(report["failed"], report)
        self.assertNotIn("MINTED", fake.devices)
        self.assertIn("FOREIGN", fake.devices)

    def test_queue_read_failure_preserves_release_evidence(self):
        import devices
        import lanes_test as existing
        fake = existing.FakeXcode("/fixture", devices=[self.device])
        with open(os.path.join(self.root, lanes.QUEUE_STATE), "w") as target:
            target.write("{")
        with patch.object(lanetest, "identity", return_value=None), \
                patch.object(devices, "alive", return_value=False):
            report = lanetest.release("proof", self.root, sim_runner=fake,
                                      lsof=lambda: "p1\nfcwd\nn/nowhere\n")
        self.assertTrue(report["failed"], report)
        self.assertTrue(os.path.isfile(os.path.join(self.path, lanetest.PIDS)))
        self.assertIn("MINTED", fake.devices)
        self.assertFalse(fake.calls)

    def test_returned_udid_survives_binding_listing_failure_and_releases(self):
        import devices
        import lanes_test as existing
        fake = existing.FakeXcode("/fixture", devices=[self.device])
        with patch.object(lanetest, "identity", return_value=("minted", "/keeper")), \
                patch.object(devices, "_run", side_effect=lambda argv, runner=None: (0, '{"devices":{}}', '')):
            lanes.sim_reserve("proof", 4242, self.root)
        with self.assertRaises(devices.DeviceError):
            lanes.sim_bind("proof", 4242, "MINTED", self.root,
                           runner=lambda argv: (1, "", "injected listing failure"))
        self.assertEqual(self.read()["simulators"][0]["udid"], "MINTED")
        fake.devices["FOREIGN"] = {**self.device, "udid": "FOREIGN"}
        with patch.object(lanetest, "identity", return_value=None), \
                patch.object(devices, "alive", return_value=False):
            report = lanetest.release("proof", self.root, sim_runner=fake,
                                      lsof=lambda: "p1\nfcwd\nn/nowhere\n")
        self.assertFalse(report["failed"], report)
        self.assertNotIn("MINTED", fake.devices)
        self.assertIn("FOREIGN", fake.devices)
        self.assertEqual(self.read()["simulators"], [])

    def deletion_route(self, route, fake):
        import devices
        from contextlib import redirect_stdout
        import io
        with patch.object(devices, "_run", side_effect=lambda argv, runner=None:
                          (0, "", "") if argv == [lanetest.PS, "-Ao", "pid=,args="]
                          else fake(argv)), \
                patch.object(devices, "alive", return_value=False), \
                patch.object(lanetest, "identity", return_value=None), \
                redirect_stdout(io.StringIO()) as output:
            if route == "release":
                return lanetest.release("proof", self.root, sim_runner=fake,
                                       lsof=lambda: "p1\nfcwd\nn/nowhere\n")
            if route == "direct":
                devices.main(["sim", "release", "proof"])
            else:
                with patch.object(devices, "container_sweep", return_value={
                        "deleted": [], "kept": [], "failed": [], "notes": [], "dry_run": False}):
                    reap.sweep_devices(False)
            return output.getvalue()

    def test_all_deletion_routes_require_bound_mint(self):
        import lanes_test as existing
        self.reserve()
        for route in ("sweep", "direct", "release"):
            with self.subTest(route=route):
                fake = existing.FakeXcode("/fixture", devices=[self.device,
                    {**self.device, "udid": "FOREIGN"}])
                self.deletion_route(route, fake)
                self.assertIn("FOREIGN", fake.devices, fake.calls)
                self.assertNotIn("MINTED", fake.devices, fake.calls)
                if route != "release":
                    self.assertTrue(os.path.isfile(os.path.join(self.path, lanetest.PIDS)))

    def test_direct_and_sweep_legacy_name_dead_pid_control(self):
        import lanes_test as existing
        for route in ("direct", "sweep"):
            with self.subTest(route=route):
                fake = existing.FakeXcode("/fixture", devices=[self.device])
                self.deletion_route(route, fake)
                self.assertNotIn("MINTED", fake.devices)

    def test_all_deletion_routes_refuse_unreadable_schema(self):
        import lanes_test as existing
        with open(os.path.join(self.root, lanes.QUEUE_STATE), "w") as target:
            target.write("{")
        for route in ("sweep", "direct", "release"):
            with self.subTest(route=route):
                fake = existing.FakeXcode("/fixture", devices=[self.device])
                try:
                    result = self.deletion_route(route, fake)
                except Exception as error:
                    result = str(error)
                self.assertIn("cannot read run queue", str(result))
                self.assertIn("MINTED", fake.devices, fake.calls)
                self.assertFalse(any(c[2] in ("delete", "shutdown") for c in fake.calls))

    def test_unrelated_admission_listing_error_keeps_slots_weight_and_rechecks(self):
        import devices
        import sys
        self.reserve()
        with lanes.queue_state(self.root) as state:
            state["settings"].update(slots=2)
            state["simulator_weight"] = 3
        before = self.read()["simulators"]
        for payload in ((1, "", "exact injected listing failure"),
                        (0, '{"devices":{"rt":[{}]}}', "")):
            lines = []
            with patch.object(devices, "_run", return_value=payload) as external, \
                    patch.object(lanes, "queue_cwd", return_value=self.root), \
                    patch.object(lanetest, "identity", return_value=("run", "/python")), \
                    patch.object(lanetest, "lease_holders", return_value=[]):
                result = lanes.queued_run("unrelated", [sys.executable, "-c", "pass"],
                    root=self.root, main=True, load=lambda: (0, 0, 0), cores=8,
                    environ={"PATH": os.environ["PATH"]}, out=lines.append, procs=lambda _: 1)
                self.assertGreater(external.call_count, 0)
            self.assertEqual(result, 0)
            self.assertTrue(any("simctl list devices:" in line and "retained" in line
                                for line in lines), lines)
            if payload[0]:
                self.assertTrue(any(payload[2] in line for line in lines), lines)
            self.assertEqual(self.read()["simulators"], before)
            self.assertEqual(lanes.queue_occupancy(self.read()), (1, 3))
            with lanes.queue_history(self.root) as history:
                self.assertEqual(history["rows"][-1]["budget"], 2)

    def test_listing_failure_full_queue_waits_and_rechecks_without_freeing_slot(self):
        import devices
        import sys
        self.reserve()
        with lanes.queue_state(self.root) as state:
            state["settings"].update(slots=1)
            state["simulator_weight"] = 3
        before = self.read()["simulators"]
        class EndWait(Exception):
            pass
        lines, sleeps = [], []
        def sleep(_seconds):
            self.assertEqual(self.read()["simulators"], before)
            self.assertEqual(lanes.queue_occupancy(self.read()), (1, 3))
            sleeps.append(True)
            if len(sleeps) == 2:
                raise EndWait()
        with patch.object(devices, "_run", return_value=(1, "", "exact full listing failure")) as external, \
                patch.object(lanes, "queue_cwd", return_value=self.root), \
                patch.object(lanetest, "identity", return_value=("run", "/python")), \
                patch.object(lanes, "_held_run", side_effect=AssertionError("must not admit")):
            with self.assertRaises(EndWait):
                lanes.queued_run("unrelated", [sys.executable, "-c", "pass"],
                    root=self.root, main=True, load=lambda: (0, 0, 0), cores=8,
                    environ={"PATH": os.environ["PATH"]}, out=lines.append,
                    sleep=sleep, procs=lambda _: 1)
            self.assertEqual(external.call_count, 2)
        self.assertEqual(sum("exact full listing failure" in line for line in lines), 2)
        self.assertEqual(self.read()["simulators"], before)

    def test_all_deletion_routes_failed_listing_never_mutate_devices(self):
        import lanes_test as existing
        self.reserve()
        class FailedListing(existing.FakeXcode):
            def __call__(self, argv):
                if argv == ["xcrun", "simctl", "list", "devices", "--json"]:
                    self.calls.append(list(argv))
                    return 1, "", "exact cleanup listing failure"
                return super().__call__(argv)
        for route in ("sweep", "direct", "release"):
            with self.subTest(route=route):
                fake = FailedListing("/fixture", devices=[self.device])
                try:
                    result = self.deletion_route(route, fake)
                except Exception as error:
                    result = str(error)
                self.assertIn("exact cleanup listing failure", str(result))
                self.assertIn("MINTED", fake.devices)
                self.assertFalse(any(c[2] in ("delete", "shutdown") for c in fake.calls))
        self.assertEqual(lanes.queue_occupancy(self.read()), (1, 1))

    def test_unrelated_admission_corrupt_record_still_fails_closed(self):
        import devices
        import sys
        self.reserve()
        with lanes.queue_state(self.root) as state:
            state["simulators"][0]["pid"] = True
        with patch.object(devices, "_run", return_value=(1, "", "listing unavailable")), \
                patch.object(lanes, "queue_cwd", return_value=self.root), \
                patch.object(lanes, "_held_run", side_effect=AssertionError("must not admit")):
            with self.assertRaisesRegex(lanes.LaneError, "invalid simulator queue record"):
                lanes.queued_run("unrelated", [sys.executable, "-c", "pass"],
                    root=self.root, main=True, load=lambda: (0, 0, 0), cores=8,
                    environ={"PATH": os.environ["PATH"]}, out=lambda _: None)

    def test_legacy_schema_upgrades_explicitly_on_first_reservation(self):
        self.assertNotIn("schema", self.read())
        self.reserve()
        state = self.read()
        self.assertEqual(state["schema"], 2)
        self.assertEqual(state["simulator_weight"], 1)
        self.assertIn("simulators", state)


class Lifecycle(unittest.TestCase):
    def test_real_sim_run_and_failed_release(self):
        import lanes_test as existing
        dev, root = existing.fake_xcode_root("lifetime")

        class FailedCleanup(existing.FakeXcode):
            fail_cleanup = True

            def __call__(self, argv):
                if self.fail_cleanup and argv[:3] in (
                        ["xcrun", "simctl", "shutdown"], ["xcrun", "simctl", "delete"]):
                    self.calls.append(list(argv))
                    return 1, "", "injected cleanup failure"
                return super().__call__(argv)

        fake = FailedCleanup(dev)
        job = "lifetimesim"
        try:
            udid, keeper, *_ = existing.run_sim(job, root, fake, show=False)
            with lanes.queue_state(root) as state:
                lanes.queue_prune(state, root, waiters=False)
                self.assertEqual(len(state.get("simulators", [])), 1,
                                 "launch exited but its booted device lost its queue holder")
                self.assertEqual(lanes.queue_occupancy(state), (1, 1))
                self.assertEqual(state["simulators"][0]["udid"], udid)
            with self.assertRaisesRegex(lanes.LaneError, "already"):
                existing.run_sim(job, root, fake, show=False)
            foreign = {"name": f"cas-sim-{job}-{keeper}", "udid": "FOREIGN", "state": "Booted"}
            fake.devices["FOREIGN"] = foreign
            report = lanetest.release(job, root, sim_runner=fake, lsof=lambda: "p1\nfcwd\nn/nowhere\n")
            self.assertTrue(report["failed"])
            lanes.sim_reconcile(root, runner=fake)
            with lanes.queue_state(root) as state:
                self.assertEqual(lanes.queue_occupancy(state), (1, 1))
            self.assertIn("FOREIGN", fake.devices)
            fake.fail_cleanup = False
            lanetest.release(job, root, sim_runner=fake, lsof=lambda: "p1\nfcwd\nn/nowhere\n")
            lanes.sim_reconcile(root, runner=fake)
            with lanes.queue_state(root) as state:
                self.assertEqual(lanes.queue_occupancy(state), (0, 0))
            self.assertIn("FOREIGN", fake.devices)
        finally:
            fake.fail_cleanup = False
            lanetest.release(job, root, sim_runner=fake, lsof=lambda: "p1\nfcwd\nn/nowhere\n")

    def test_existing_one_at_time_boot_guards(self):
        import lanes_test as existing
        before = len(existing.failures)
        existing.sim_boot_waits_for_the_one_machine_slot()
        self.assertEqual(existing.failures[before:], [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
