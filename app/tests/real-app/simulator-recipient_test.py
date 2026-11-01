"""Guard ordering checks; real paired-app acceptance is a separate required tier."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location(
    "simulator_recipient", Path(__file__).with_name("simulator-recipient.py"))
if spec is None or spec.loader is None:
    raise ImportError("cannot load simulator recipient")
recipient = importlib.util.module_from_spec(spec)
spec.loader.exec_module(recipient)
lanes = recipient.lanes


class RecipientGuards(unittest.TestCase):
    def setUp(self):
        self.root = "/owned"
        self.base = "/owned/hylla-lanetest-mentions"
        self.data = self.base + "/data"
        self.home = self.base + "/home"
        self.workspace = self.home + "/workspace"
        self.effects = []
        self.mocks = {}
        defaults = {
            "_lane_data": self.data,
            "lane_app_port": (101, 1234),
            "lane_listener": 101,
            "recorded_app": True,
            "lane_sim": {"name": "cas-sim-mentions-202", "udid": "owned-sim"},
            "lane_cli": "/owned/hylla-gate-lane-mentions/debug/hylla",
            "lane_identities": ("app.hylla.test.slot0",),
            "lane_session": Mock(),
            "_end_session": None,
        }
        for name, result in defaults.items():
            self.mocks[name] = self.enterContext(patch.object(lanes, name, return_value=result))
        self.setup_home = self.enterContext(patch.object(
            lanes.lanetest, "home_env", side_effect=self.home_env))
        self.enterContext(patch.object(lanes.lanetest, "testdir", return_value=self.base))
        self.spawn = self.enterContext(patch.object(recipient.subprocess, "Popen"))

    def home_env(self, *_args):
        self.effects.append("home")
        home = {"HOME": self.home, "ZDOTDIR": self.home,
                "HISTFILE": self.home + "/.zsh_history"}
        home.update({key: os.path.join(self.home, value)
                     for key, value in lanes.lanetest.HOME_DIRS.items()})
        return home, self.workspace

    def prepare(self):
        return recipient.prepare(self.root, "owned-sim", 202)

    def refused_without_setup(self):
        with self.assertRaises(lanes.LaneError):
            self.prepare()
        self.setup_home.assert_not_called()
        self.spawn.assert_not_called()

    def test_missing_minted_data_refuses_before_effect(self):
        self.mocks["_lane_data"].side_effect = lanes.LaneError("missing marker")
        self.refused_without_setup()
        self.mocks["lane_app_port"].assert_not_called()

    def test_listener_mismatch_refuses_before_effect(self):
        self.mocks["lane_listener"].return_value = 303
        self.refused_without_setup()

    def test_stale_app_refuses_before_effect(self):
        self.mocks["recorded_app"].return_value = False
        self.refused_without_setup()
        self.mocks["lane_session"].assert_not_called()

    def test_foreign_or_stale_simulator_refuses_before_effect(self):
        self.mocks["lane_sim"].side_effect = lanes.LaneError("no live recorded keeper")
        self.refused_without_setup()

    def test_keeper_mismatch_refuses_before_effect(self):
        self.mocks["lane_sim"].return_value = {"name": "cas-sim-mentions-303"}
        self.refused_without_setup()

    def test_session_identity_refusal_precedes_home(self):
        self.mocks["lane_session"].side_effect = lanes.LaneError("wrong app identifier")
        self.refused_without_setup()

    def test_explicit_simulator_required(self):
        with self.assertRaises(lanes.LaneError):
            recipient.prepare(self.root, "", 202)
        self.mocks["_lane_data"].assert_not_called()
        self.setup_home.assert_not_called()

    def test_control_nonrepo_workspace_needs_no_project_or_seed(self):
        with patch.dict(os.environ, {"SECRET_TOKEN": "must-not-copy", "NODE_OPTIONS": "bad",
                                     "HOME": "/real-home", "HYLLA_DATA_DIR": "/real-data"}):
            env = self.prepare()
        self.assertEqual(env["HYLLA_SIM_RECIPIENT_CWD"], self.workspace)
        self.assertEqual(env["HOME"], self.home)
        self.assertEqual(env["HYLLA_DATA_DIR"], self.data)
        self.assertNotIn("SECRET_TOKEN", env)
        self.assertNotIn("NODE_OPTIONS", env)
        self.assertNotIn("/real-home", env.values())
        self.mocks["lane_sim"].assert_called_once_with(
            "mentions", self.root, udid="owned-sim")
        self.mocks["_end_session"].assert_called_once()
        self.spawn.assert_not_called()

    def test_escaping_home_refuses_before_spawn(self):
        self.setup_home.side_effect = None
        self.setup_home.return_value = ({"HOME": "/real-home"}, self.workspace)
        with self.assertRaises(lanes.LaneError):
            self.prepare()
        self.spawn.assert_not_called()

    def test_changed_second_verification_refuses_without_spawn(self):
        for changed in [("/changed-data", "owned-cli"), (self.data, "changed-cli")]:
            with self.subTest(changed=changed), patch.object(
                    recipient, "verify", side_effect=[(self.data, "owned-cli"), changed]), \
                    patch.object(lanes.reap, "_root", return_value=self.root), \
                    patch.object(sys, "argv", ["recipient", "--udid", "owned-sim",
                                               "--keeper-pid", "202"]):
                with self.assertRaisesRegex(lanes.LaneError, "resources changed"):
                    recipient.main()
                self.spawn.assert_not_called()

    def test_second_ownership_refusal_prevents_spawn_after_home_setup(self):
        with patch.object(recipient, "verify", side_effect=[
                (self.data, "owned-cli"), lanes.LaneError("stale keeper")]), \
                patch.object(lanes.reap, "_root", return_value=self.root), \
                patch.object(sys, "argv", ["recipient", "--udid", "owned-sim",
                                           "--keeper-pid", "202"]):
            with self.assertRaisesRegex(lanes.LaneError, "stale keeper"):
                recipient.main()
        self.setup_home.assert_called_once()
        self.spawn.assert_not_called()

    def test_accepted_launch_rechecks_ownership_and_spawns_only_internal_child(self):
        child = self.spawn.return_value
        child.pid = 404
        child.wait.return_value = 0
        child.poll.return_value = 0
        with patch.object(lanes.reap, "_root", return_value=self.root), \
                patch.object(lanes.lanetest, "record") as record, \
                patch.object(recipient.signal, "signal"), \
                patch.object(sys, "argv", ["recipient", "--udid", "owned-sim",
                                           "--keeper-pid", "202"]):
            self.assertEqual(recipient.main(), 0)
        self.assertEqual(self.mocks["_lane_data"].call_count, 2)
        self.assertEqual(self.mocks["lane_session"].call_count, 2)
        self.spawn.assert_called_once()
        args, kwargs = self.spawn.call_args
        recipient_file = recipient.__file__
        if recipient_file is None:
            self.fail("loaded simulator recipient must have a source path")
        self.assertEqual(args[0], ["node", str(Path(recipient_file).with_suffix(".ts"))])
        self.assertEqual(kwargs["env"]["HOME"], self.home)
        self.assertEqual(kwargs["env"]["HYLLA_DATA_DIR"], self.data)
        self.assertEqual(kwargs["stdin"], subprocess.PIPE)
        record.assert_called_once_with("mentions", 404, "recipient", self.root)
        child.wait.assert_called_once_with(timeout=1800)
        child.terminate.assert_not_called()

    def test_argument_errors_precede_owned_resource_checks(self):
        for args in [[], ["--udid", "owned-sim", "--keeper-pid", "not-an-integer"]]:
            with self.subTest(args=args), patch.object(sys, "argv", ["recipient", *args]):
                with self.assertRaises(lanes.LaneError):
                    recipient.main()
        self.mocks["_lane_data"].assert_not_called()
        self.setup_home.assert_not_called()
        self.spawn.assert_not_called()


class RecipientHomeFilesystem(unittest.TestCase):
    def setUp(self):
        self.box = Path(self.enterContext(tempfile.TemporaryDirectory(
            dir="/private/tmp", prefix="recipient-home-test-"))).resolve()
        self.root = self.box / "owned"
        self.root.mkdir()
        (self.root / lanes.reap.MARKER).write_text(str(self.root) + "\n", encoding="utf-8")
        self.base = Path(lanes.lanetest.testdir(recipient.JOB, str(self.root)))
        self.base.mkdir()
        (self.base / lanes.lanetest.MARKER).write_text(
            recipient.JOB + "\n", encoding="utf-8")
        self.data = self.base / "data"
        self.data.mkdir()
        self.home = self.base / "home"
        self.home.mkdir()
        self.outside = self.box / "outside"
        self.outside.mkdir()
        self.sentinel = self.outside / "sentinel"
        self.sentinel.write_bytes(b"outside must remain untouched\n")
        self.enterContext(patch.dict(os.environ, {
            lanes.reap.SCRATCH_VAR: str(self.root),
            lanes.reap.CONFINE_VAR: str(self.box),
        }, clear=True))

    def test_real_home_local_symlink_refuses_without_outside_writes(self):
        (self.home / ".local").symlink_to(self.outside, target_is_directory=True)
        before = self.sentinel.read_bytes()
        with self.assertRaisesRegex(
                (lanes.LaneError, lanes.lanetest.LaneTestError), "symlink|escapes"):
            recipient.launch_env(str(self.root), str(self.data))
        self.assertEqual(sorted(path.name for path in self.outside.iterdir()), ["sentinel"])
        self.assertEqual(self.sentinel.read_bytes(), before)
        self.assertTrue((self.home / ".local").is_symlink())

    def test_real_home_nonsymlink_control_creates_owned_xdg_dirs(self):
        env, workspace = recipient.launch_env(str(self.root), str(self.data))
        self.assertEqual(Path(env["HOME"]), self.home)
        self.assertEqual(Path(workspace), self.home / "workspace")
        self.assertTrue(Path(workspace).is_dir())
        self.assertEqual(env[lanes.DATA_DIR_VAR], str(self.data))
        for key, relative in lanes.lanetest.HOME_DIRS.items():
            with self.subTest(key=key):
                path = Path(env[key])
                self.assertEqual(path, self.home / relative)
                self.assertTrue(path.is_dir())
                self.assertTrue(path.resolve().is_relative_to(self.base))
        self.assertTrue((self.home / ".local" / "share").is_dir())
        self.assertTrue((self.home / ".local" / "state").is_dir())
        self.assertEqual(sorted(path.name for path in self.outside.iterdir()), ["sentinel"])
        self.assertEqual(self.sentinel.read_bytes(), b"outside must remain untouched\n")


class RecipientArguments(unittest.TestCase):
    def invoke(self, *args):
        return subprocess.run(
            [sys.executable, "-B", str(Path(__file__).with_name("simulator-recipient.py")),
             *args], capture_output=True, text=True, timeout=30)

    def test_missing_and_noninteger_arguments_report_json(self):
        for args, expected in [([], "required"),
                               (["--udid", "owned-sim", "--keeper-pid", "bad"],
                                "invalid int value")]:
            with self.subTest(args=args):
                result = self.invoke(*args)
                self.assertEqual(result.returncode, 1, result.stderr)
                error = json.loads(result.stdout)
                self.assertEqual(error["kind"], "recipient-error")
                self.assertIn(expected, error["message"])
                self.assertEqual(result.stderr, "")

    def test_help_remains_successful_without_resource_checks(self):
        result = self.invoke("--help")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("--keeper-pid", result.stdout)
        self.assertEqual(result.stderr, "")


if __name__ == "__main__":
    unittest.main()
