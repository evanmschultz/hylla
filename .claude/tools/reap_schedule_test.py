"""The hourly sweep: a launchd agent that runs `reap.py sweep` with the declared scratch env,
written and loaded by `reap.py schedule`, never by hand. It never trims the standing gate dirs:
their incremental caches keep every gate warm."""
import os
import plistlib
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(__file__))
import reap  # noqa: E402

DECLARED = {reap.SCRATCH_VAR: "/Volumes/Scratch", reap.IDLE_VAR: "24",
            reap.MIN_FREE_VAR: "40", "HOME": "/Users/someone", "SECRET_TOKEN": "never-copied"}


class Schedule(unittest.TestCase):
    def test_the_agent_runs_the_plain_sweep_hourly_from_this_checkout(self):
        plist = reap.schedule_plist(DECLARED, python="/opt/py/bin/python3")
        self.assertEqual(plist["Label"], reap.SCHEDULE_LABEL)
        self.assertEqual(plist["StartInterval"], 3600)
        self.assertEqual(plist["ProgramArguments"],
                         ["/opt/py/bin/python3", "-B", os.path.join(reap.REPO, ".claude", "tools",
                                                                    "reap.py"),
                          "sweep"])
        self.assertEqual(plist["WorkingDirectory"], reap.REPO)
        log = os.path.join("/Volumes/Scratch", reap.SCHEDULE_LOG)
        self.assertEqual((plist["StandardOutPath"], plist["StandardErrorPath"]), (log, log))

    def test_the_agent_carries_only_the_declared_scratch_names_never_other_env(self):
        env = reap.schedule_plist(DECLARED, python="/opt/py/bin/python3")["EnvironmentVariables"]
        self.assertEqual(env[reap.SCRATCH_VAR], "/Volumes/Scratch")
        self.assertEqual(env[reap.IDLE_VAR], "24")
        self.assertEqual(env[reap.MIN_FREE_VAR], "40")
        self.assertNotIn("SECRET_TOKEN", env)
        self.assertNotIn(reap.SESSION_ROOT_VAR, env)
        # The sweep's device arm runs xcrun and docker; launchd's own PATH holds neither tool dir.
        self.assertIn("/usr/bin", env["PATH"].split(":"))
        self.assertIn("/opt/py/bin", env["PATH"].split(":"))

    def test_an_undeclared_root_or_idle_window_refuses_before_writing(self):
        for missing in (reap.SCRATCH_VAR, reap.IDLE_VAR):
            env = {k: v for k, v in DECLARED.items() if k != missing}
            with tempfile.TemporaryDirectory() as agents:
                with self.assertRaises(reap.ReapError) as caught:
                    reap.schedule_install(env, agents_dir=agents, launchctl=self.fail,
                                          python="/opt/py/bin/python3")
                self.assertIn(missing, str(caught.exception))
                self.assertEqual(os.listdir(agents), [])

    def test_install_writes_the_plist_then_replaces_any_loaded_agent(self):
        calls = []
        with tempfile.TemporaryDirectory() as agents:
            path = reap.schedule_install(DECLARED, agents_dir=agents, uid=501,
                                         launchctl=lambda argv: calls.append(argv) or 0,
                                         python="/opt/py/bin/python3")
            self.assertEqual(path, os.path.join(agents, reap.SCHEDULE_LABEL + ".plist"))
            with open(path, "rb") as fh:
                self.assertEqual(plistlib.load(fh)["Label"], reap.SCHEDULE_LABEL)
        self.assertEqual(calls, [["launchctl", "bootout", f"gui/501/{reap.SCHEDULE_LABEL}"],
                                 ["launchctl", "bootstrap", "gui/501", path]])

    def test_a_failed_bootstrap_is_loud(self):
        with tempfile.TemporaryDirectory() as agents:
            with self.assertRaises(reap.ReapError) as caught:
                reap.schedule_install(DECLARED, agents_dir=agents, uid=501,
                                      launchctl=lambda argv: 5 if "bootstrap" in argv else 0,
                                      python="/opt/py/bin/python3")
        self.assertIn("bootstrap", str(caught.exception))

    def test_remove_unloads_then_deletes_the_plist(self):
        calls = []
        with tempfile.TemporaryDirectory() as agents:
            path = reap.schedule_install(DECLARED, agents_dir=agents, uid=501,
                                         launchctl=lambda argv: 0, python="/opt/py/bin/python3")
            reap.schedule_remove(agents_dir=agents, uid=501,
                                 launchctl=lambda argv: calls.append(argv) or 0)
            self.assertFalse(os.path.exists(path))
        self.assertEqual(calls, [["launchctl", "bootout", f"gui/501/{reap.SCHEDULE_LABEL}"]])


if __name__ == "__main__":
    unittest.main()
