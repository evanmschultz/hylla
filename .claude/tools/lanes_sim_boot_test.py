"""A lane simulator's keeper owns it for a bounded time: an agent that dies leaves its simulator
"owned" until the keeper's sleep ends, and the sweep cannot take it before then."""
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes  # noqa: E402


class Captured(Exception):
    pass


class KeeperTtl(unittest.TestCase):
    def ttl_s(self, *extra):
        got = {}

        def sim_run(job, app, bundle_id, device_type, runtime, ttl_s, **_):
            got["ttl_s"] = ttl_s
            raise Captured
        with patch.object(lanes, "sim_run", sim_run), self.assertRaises(Captured):
            lanes.main(["sim", "job", "--app", "/x/App.app", "--bundle-id", "b", *extra])
        return got["ttl_s"]

    def test_the_default_keeper_lease_is_under_two_hours(self):
        self.assertEqual(self.ttl_s(), lanes.SIM_KEEPER_TTL_MIN * 60)
        self.assertLess(lanes.SIM_KEEPER_TTL_MIN, 120)

    def test_a_longer_run_still_asks_for_more(self):
        self.assertEqual(self.ttl_s("--ttl-minutes", "90"), 90 * 60)


if __name__ == "__main__":
    unittest.main()
