"""The no-selector gate entry must reach every handover guard group."""

import ast
import contextlib
import io
import sys
import unittest
from pathlib import Path


class HandoverWiringTest(unittest.TestCase):
    def test_normal_entry_runs_handover_groups_once(self):
        source = Path(__file__).with_name("land_test.py")
        tree = ast.parse(source.read_text())
        main = next(node for node in tree.body
                    if isinstance(node, ast.FunctionDef) and node.name == "main")
        calls = []
        namespace = {
            "sys": type("Args", (), {"argv": [str(source)]})(),
            "REFUSED": [], "ALLOWED": [],
            "TOOL": source.with_name("land.py"),
        }
        for node in tree.body:
            if isinstance(node, ast.FunctionDef) and node.name.endswith("_failures"):
                def record(name=node.name):
                    calls.append(name)
                    return []
                namespace[node.name] = record
        # Execute the real entry body, without importing its git/process fixture setup.
        exec(compile(ast.Module(body=[main], type_ignores=[]), str(source), "exec"), namespace)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(namespace["main"](), 0)
        for name in ("handover_fixture_failures", "handover_cli_transfer_failures",
                     "handover_cli_tempfailure_failures", "handover_cli_emission_failures",
                     "handover_cli_race_failures", "handover_queue_schema_failures"):
            self.assertEqual(calls.count(name), 1, name)


if __name__ == "__main__":
    unittest.main()
