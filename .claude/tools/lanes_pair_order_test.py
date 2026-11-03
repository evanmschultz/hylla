"""Pair refusals preserve the real desktop declaration and public listener."""

import contextlib
import copy
import os
import socket
import subprocess
import sys
import time
from unittest.mock import patch

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import lanes_declare_test as dt  # noqa: E402
import lanes_pair_test as pt  # noqa: E402
import reap  # noqa: E402
import lanetest  # noqa: E402


def listening(addr):
    host, port = addr.rsplit(":", 1)
    try:
        with socket.create_connection((host, int(port)), timeout=0.2):
            return True
    except OSError:
        return False


def require_listener(addr):
    deadline = time.monotonic() + 5
    while not listening(addr):
        if time.monotonic() >= deadline:
            raise AssertionError(f"prior public listener not reachable at {addr}")
        time.sleep(0.05)


@contextlib.contextmanager
def running(real, **phone_options):
    bundle, ident, slot = real["slot"]
    with dt.real_lane("x", bundle, ident, slot) as desktop, \
            pt.phone("x", desktop["root"], **phone_options) as phone:
        view = dt.ask(desktop["port"], "remote_link_settings_show")
        prior = copy.deepcopy(view.get("settings") or view["shipped"])
        prior.update(enabled=True, listen=f"127.0.0.1:{lanes._free_port()}")
        dt.ask(desktop["port"], "remote_link_settings_save", {"settings": prior})
        dt.ask(desktop["port"], "remote_pairing_offering", {"shown": True})
        require_listener(prior["listen"])
        yield desktop, phone, prior


def refused_pair(desktop, phone, declare_list=None, restore_fails=False, unreadable=False,
                 offering_reply=None):
    saves = []
    offering_calls = []
    original = lanes.WebDriver.invoke

    def invoke(wd, cmd, args=None):
        if offering_reply and cmd == "remote_pairing_offering":
            offering_calls.append(args)
            assert len(offering_calls) == 1, "unknown offering state was blindly retried"
            original(wd, cmd, args)
            if offering_reply == "lost":
                raise lanes.LaneError("injected lost offering reply")
            return None
        if unreadable and cmd == "remote_link_settings_show":
            answer = original(wd, cmd, args)
            return {**answer, "settings": None, "unreadable": "injected unreadable entry"}
        if cmd == "remote_link_settings_save":
            assert args is not None
            saves.append(copy.deepcopy(args["settings"]))
            if restore_fails and len(saves) == 2:
                raise lanes.LaneError("injected restore transport refusal")
        return original(wd, cmd, args)

    env = {key: phone["env"][key] for key in ("PATH", pt.LOG_VAR, pt.CONF_VAR)}
    with patch.dict(os.environ, env), patch.object(lanes.WebDriver, "invoke", invoke), \
            patch.object(lanes, "PAIR_WAIT_S", 0):
        try:
            lanes.pair(reap.REPO, "x", desktop["port"], root=desktop["root"],
                       declare_list=declare_list, out=lambda _message: None)
        except lanes.LaneError as error:
            return str(error), saves
    raise AssertionError("pair unexpectedly succeeded")


def conserved(desktop, prior):
    after = dt.ask(desktop["port"], "remote_link_settings_show")
    assert after["settings"] == prior, "pair refusal changed the actual saved declaration"
    assert after["listening"] is True, "pair refusal disabled the real listener"
    require_listener(prior["listen"])


def locked_refusal(real, declaration):
    with running(real, labels={"Unlock": 180}) as (desktop, phone, prior):
        error, saves = refused_pair(desktop, phone, declaration)
        assert "Show more" in error or "pair" in error.lower(), error
        print(f"STAGE locked refusal, declare={declaration!r}")
        conserved(desktop, prior)
        assert saves == [], "locked refusal wrote a desktop declaration before preflight"
        print("STAGE exact declaration and listener A conserved; zero saves")


def locked_refusal_preserves_declaration_and_listener(real):
    locked_refusal(real, None)


def locked_declare_refusal_preserves_declaration_and_listener(real):
    locked_refusal(real, "full-app")


def post_save_failure_restores_declaration_and_listener(real):
    with running(real, text_fails=True) as (desktop, phone, prior):
        error, saves = refused_pair(desktop, phone)
        assert "ui text" in error, "failure did not reach the intended phone text boundary"
        assert saves and saves[0]["listen"] != prior["listen"], "no real endpoint change occurred"
        print("STAGE phone text failed after actual endpoint A to B save")
        conserved(desktop, prior)
        assert saves[-1] == prior, "failure did not restore the exact prior declaration"
        assert "restor" in error.lower(), "failure did not name the restore result"
        print("STAGE inherited offering retained; exact row and listener A restored")


def offering_returns_prior_state_for_the_calling_window(real):
    bundle, ident, slot = real["slot"]
    with dt.real_lane("x", bundle, ident, slot) as desktop:
        port = desktop["port"]
        first = dt.ask(port, "remote_pairing_offering", {"shown": True})
        second = dt.ask(port, "remote_pairing_offering", {"shown": True})
        hidden = dt.ask(port, "remote_pairing_offering", {"shown": False})
        hidden_again = dt.ask(port, "remote_pairing_offering", {"shown": False})
        assert (first, second, hidden, hidden_again) == (False, True, True, False)
        print("STAGE real Tauri offering returns off/on/on/off prior states")


def disabled_row_is_restored_after_text_failure(real):
    with running(real, text_fails=True) as (desktop, phone, prior):
        prior["enabled"] = False
        dt.ask(desktop["port"], "remote_pairing_offering", {"shown": False})
        dt.ask(desktop["port"], "remote_link_settings_save", {"settings": prior})
        error, saves = refused_pair(desktop, phone)
        assert "ui text" in error, error
        after = dt.ask(desktop["port"], "remote_link_settings_show")
        assert after["settings"] == prior
        assert after["listening"] is False
        assert not listening(prior["listen"])
        assert saves[-1] == prior
        assert "restored" in error, error
        assert dt.ask(desktop["port"], "remote_pairing_offering", {"shown": False}) is False
        print("STAGE disabled row restored; owned offering off; listener absent")


def fresh_desktop_has_a_restorable_seed(real):
    bundle, ident, slot = real["slot"]
    with dt.real_lane("x", bundle, ident, slot) as desktop:
        view = dt.ask(desktop["port"], "remote_link_settings_show")
        assert isinstance(view["settings"], dict), "normal fresh desktop has no seeded row"
        assert view.get("unreadable") is None
        print("STAGE fresh real desktop startup seeded a restorable phone-link row")


def failed_restore_names_both_errors(real):
    with running(real, text_fails=True) as (desktop, phone, prior):
        error, saves = refused_pair(desktop, phone, restore_fails=True)
        assert len(saves) == 2
        assert "ui text" in error and "injected restore transport refusal" in error, error
        assert "restoring the prior phone-link declaration failed" in error, error
        assert dt.ask(desktop["port"], "remote_link_settings_show")["settings"] != prior
        print("STAGE real initial save; injected restore transport refusal named beside text failure")


def absent_row_refuses_then_declare_provisions(real):
    exe = os.environ.get("XTASK_PAIR_ORDER_CLI")
    assert exe and os.path.isfile(exe) and os.access(exe, os.X_OK), \
        "XTASK_PAIR_ORDER_CLI must name the lane's executable CLI"
    bundle, ident, slot = real["slot"]
    with dt.real_lane("x", bundle, ident, slot) as desktop, \
            pt.phone("x", desktop["root"], text_fails=True) as phone:
        env = {k: v for k, v in os.environ.items() if not k.startswith("HYLLA_")}
        env.update(HYLLA_DATA_DIR=desktop["data"], HYLLA_TEST_NO_REAL_DATA_DIR="1")
        deleted = subprocess.run([exe, "settings", "reset", "phone_link"],
                                 env=env, capture_output=True, text=True, timeout=60)
        assert deleted.returncode == 0, deleted.stderr
        assert dt.ask(desktop["port"], "remote_link_settings_show")["settings"] is None
        error, saves = refused_pair(desktop, phone)
        command = (f"python3 -B {reap.REPO}/.claude/tools/lanes.py declare x full-app "
                   f"--port {desktop['port']} --lane {reap.REPO}")
        assert "restorable phone-link declaration is required" in error and command in error, error
        assert saves == []
        assert dt.ask(desktop["port"], "remote_link_settings_show")["settings"] is None
        lanes.declare(reap.REPO, "x", "full-app", desktop["port"], desktop["root"])
        provisioned = dt.ask(desktop["port"], "remote_link_settings_show")["settings"]
        assert isinstance(provisioned, dict)
        assert provisioned["commands"] == dt.ask(desktop["port"], "remote_link_settings_show")["fullAppCommands"]
        error, saves = refused_pair(desktop, phone)
        assert "ui text" in error and saves, error
        assert dt.ask(desktop["port"], "remote_link_settings_show")["settings"] == provisioned
        print("STAGE actual absence refused with exact declare command; command provisions; pairing reaches text")


def unreadable_boundary_refuses_without_saves(real):
    with running(real) as (desktop, phone, prior):
        error, saves = refused_pair(desktop, phone, unreadable=True)
        assert "restorable phone-link declaration is required" in error, error
        assert saves == []
        conserved(desktop, prior)
        print("STAGE injected unreadable reply refused; actual row/listener unchanged; zero saves")


def unknown_offering_reply_fails_loud_without_guessing(real):
    for reply in ("lost", "malformed"):
        with running(real, text_fails=True) as (desktop, phone, prior):
            error, saves = refused_pair(desktop, phone, offering_reply=reply)
            assert "unresolved cleanup" in error and "window `main` unknown" in error, error
            assert "may still be on" in error, error
            assert saves[-1] == prior
            conserved(desktop, prior)
            print(f"STAGE {reply} reply after native mutation: named unknown state, no offering retry")


def native_relisten_error_reverts_offering_mark(real):
    bundle, ident, slot = real["slot"]
    with dt.real_lane("x", bundle, ident, slot) as desktop:
        port = desktop["port"]
        view = dt.ask(port, "remote_link_settings_show")
        row = copy.deepcopy(view["settings"])
        with socket.socket() as occupied:
            occupied.bind(("127.0.0.1", 0))
            occupied.listen()
            row.update(enabled=True, listen=f"127.0.0.1:{occupied.getsockname()[1]}")
            dt.ask(port, "remote_link_settings_save", {"settings": row})
            try:
                dt.ask(port, "remote_pairing_offering", {"shown": True})
            except AssertionError as error:
                assert "prior pairing-offering state restored" in str(error), str(error)
            else:
                raise AssertionError("occupied listener did not cause the intended native error")
            prior = dt.ask(port, "remote_pairing_offering", {"shown": False})
            assert prior is False, "native relisten error left the offering mark on"
        print("STAGE real bind refusal surfaced; native offering mark reverted before error")


def main():
    cases = [locked_refusal_preserves_declaration_and_listener,
             locked_declare_refusal_preserves_declaration_and_listener,
             post_save_failure_restores_declaration_and_listener,
             disabled_row_is_restored_after_text_failure,
             offering_returns_prior_state_for_the_calling_window,
             failed_restore_names_both_errors,
             fresh_desktop_has_a_restorable_seed,
             absent_row_refuses_then_declare_provisions,
             unreadable_boundary_refuses_without_saves,
             unknown_offering_reply_fails_loud_without_guessing,
             native_relisten_error_reverts_offering_mark]
    failures = []
    ended = []
    with dt.real_desktops() as real:
        if real is None:
            return 1
        wrapped = []
        for case in cases:
            def run(case=case):
                case(real)
                print(f"PASS {case.__name__}")
            run.__name__ = case.__name__
            wrapped.append(run)
        ended = lanetest.run_cases(wrapped, failures, "LANES_PAIR_ORDER_CASES")
    failures.extend(dt.failures)
    return lanetest.finish_cases("lanes_pair_order", "LANES_PAIR_ORDER_CASES", ended, failures)


if __name__ == "__main__":
    sys.exit(main())
