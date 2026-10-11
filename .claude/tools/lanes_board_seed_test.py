"""`lanes.py board-seed` against a stand-in `hylla` that records what it was given, and against the
real lane CLI when one is built.

The stand-in sits where `lanes.py cli <job>` puts the lane's binary and writes its argv, env, cwd
and stdin beside itself, then answers the way `hylla serve` does. So the verb's own guards, the env
it hands the CLI and the JSON-RPC it sends are read from the child, never from the code under test.
The real tier runs the same verb on a real `hylla` from a lane build dir, in a data dir under BOX,
and is SKIP when no lane has built one.

Every case runs the real CLI in a child process, so exit codes are the ones an agent sees. Every
scratch root is under BOX, and CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.

    python3 -B .claude/tools/lanes_board_seed_test.py
"""

import atexit
import contextlib
import glob
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanetest  # noqa: E402
import reap  # noqa: E402

LANES = os.path.join(TOOLS, "lanes.py")
# Named here, never read from lanes.py: a suite that takes them from the code under test cannot
# catch the code naming the wrong ones.
DATA_VAR = "HYLLA_DATA_DIR"
NO_REAL_VAR = "HYLLA_TEST_NO_REAL_DATA_DIR"
AUTHOR = "orchestrator"
# Where a built lane CLI lives; the real tier takes the newest, or the one this names.
REAL_CLI_VAR = "LANES_BOARD_SEED_CLI"


def _real_cli_glob():
    """Built lane CLIs under this machine's declared scratch root, read before any case declares a
    root of its own; a stand-in text when none is declared, which no glob matches."""
    try:
        return os.path.join(reap.scratch_root(), "hylla-gate-lane-*", "debug", "hylla")
    except reap.ReapError:
        return "<no declared scratch root>/hylla-gate-lane-*/debug/hylla"


REAL_CLI_GLOB = _real_cli_glob()

BOX = os.path.realpath(tempfile.mkdtemp(prefix="lanes-board-seed-test-box-"))
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)

failures = []
ran = []

# hylla-settings' UnsupportedSchemaVersion, verbatim: what a CLI built before the lane app's newest
# settings migration says on opening the settings.db that app wrote.
SCHEMA_REFUSAL = ("This settings file is from a newer Hylla. Update Hylla to open it. "
                  "(settings.db schema version 47; this Hylla reads up to 45)")

STUB = r'''#!{python} -B
import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
SCHEMA_REFUSAL = {schema!r}
mode_file = os.path.join(here, "mode")
mode = open(mode_file).read().strip() if os.path.exists(mode_file) else "ok"
if sys.argv[1:2] != ["serve"]:
    with open(os.path.join(here, "settings.jsonl"), "a") as fh:
        fh.write(json.dumps({{"argv": sys.argv[1:], "env": dict(os.environ),
                             "cwd": os.getcwd()}}) + "\n")
    if sys.argv[1:4] == ["--json", "settings", "get"]:
        key = sys.argv[4]
        fields = []
        if mode == "declared" and key == "models.embed_content":
            fields = [{{"key": key + ".embedding_dim", "value": 1536,
                        "source": "settings:" + key}}]
        print(json.dumps({{"key": key, "fields": fields}}))
        sys.exit(0)
    if sys.argv[1:3] == ["settings", "set"]:
        if mode == "set-refused":
            print("Error: providers.fixture.timeout_ms must be above 0", file=sys.stderr)
            sys.exit(1)
        print("saved " + sys.argv[3])
        sys.exit(0)
    print("stub: unknown command " + " ".join(sys.argv[1:]), file=sys.stderr)
    sys.exit(2)
lines = sys.stdin.read().splitlines()
with open(os.path.join(here, "record.json"), "w") as fh:
    json.dump({{"argv": sys.argv[1:], "env": dict(os.environ), "cwd": os.getcwd(),
               "stdin": lines}}, fh)
if mode == "die":
    print("fatal: cannot open work.db", file=sys.stderr)
    sys.exit(2)
if mode == "schema-exit":
    print("Error: " + SCHEMA_REFUSAL, file=sys.stderr)
    sys.exit(1)
TOOLS = {{"create": "hylla_card_create", "move": "hylla_card_move", "attach": "hylla_card_attach",
         "comment": "hylla_card_comment"}}
for line in lines:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "initialize":
        if mode == "init-error":
            out = {{"error": {{"code": -32603, "message": "settings.db is locked"}}}}
        elif mode == "schema-rpc":
            out = {{"error": {{"code": -32603, "message": SCHEMA_REFUSAL}}}}
        else:
            out = {{"result": {{"protocolVersion": msg["params"]["protocolVersion"],
                              "capabilities": {{"tools": {{}}}},
                              "serverInfo": {{"name": "stub", "version": "0"}}}}}}
    elif mode == "rpc-error":
        out = {{"error": {{"code": -32602, "message": "item 1 (`hylla_card_move`) refused: column "
                         "`nope` is not declared; nothing was written",
                         "data": {{"hylla_error": "column-undeclared", "batch_index": 1}}}}}}
    elif mode == "is-error":
        out = {{"result": {{"isError": True,
                          "content": [{{"type": "text", "text": "store unavailable: disk full"}}]}}}}
    else:
        items = msg["params"]["arguments"]["items"]
        outcomes = []
        for i, item in enumerate(items):
            result = {{"card_id": item.get("card_key") or f"minted-{{i}}"}}
            outcomes.append({{"index": i, "tool": TOOLS.get(item["op"], item["op"]),
                             "status": "landed", "result": result}})
        out = {{"result": {{"content": [{{"type": "text", "text": "ok"}}],
                          "structuredContent": {{"items": outcomes}}}}}}
    print(json.dumps({{"jsonrpc": "2.0", "id": msg["id"], **out}}), flush=True)
'''


def fail(msg):
    failures.append(msg)


@contextlib.contextmanager
def lane(job="x", minted=True, marker=None, cli="stub", mode="ok"):
    """A scratch root with `hylla-lanetest-<job>` as lanetest mints it (or not), and at the path
    `lanes.py cli` builds to: the stand-in (`cli="stub"`), nothing (None), or a link to a real
    binary (its path). Yields (root, the binary's dir)."""
    root = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="root-"))
    reap.init_root(root, repo=reap.REPO)
    saved = os.environ.get(reap.SCRATCH_VAR)
    os.environ[reap.SCRATCH_VAR] = root
    if minted:
        lanetest.ensure(job, root)
        if marker is not None:
            with open(os.path.join(root, lanetest.TESTDIR_PREFIX + job, lanetest.MARKER),
                      "w") as fh:
                fh.write(marker + "\n")
    bindir = os.path.join(root, reap.LANE_PREFIX + job, "debug")
    os.makedirs(bindir)
    exe = os.path.join(bindir, "hylla")
    if cli == "stub":
        with open(exe, "w", encoding="utf-8") as fh:
            fh.write(STUB.format(python=sys.executable, schema=SCHEMA_REFUSAL))
        os.chmod(exe, 0o755)
        with open(os.path.join(bindir, "mode"), "w", encoding="utf-8") as fh:
            fh.write(mode)
    elif cli is not None:
        os.symlink(cli, exe)
    try:
        yield root, bindir
    finally:
        if saved is None:
            os.environ.pop(reap.SCRATCH_VAR, None)
        else:
            os.environ[reap.SCRATCH_VAR] = saved


def batch_file(content):
    """A batch file under BOX holding `content` (JSON-dumped unless it is a str)."""
    fd, path = tempfile.mkstemp(dir=BOX, prefix="batch-", suffix=".json")
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        fh.write(content if isinstance(content, str) else json.dumps(content))
    return path


def seed(*argv, env=None, cwd=None):
    """(exit code, stdout, stderr) of the real CLI."""
    p = subprocess.run([sys.executable, "-B", LANES, "board-seed", *argv], capture_output=True,
                       text=True, timeout=300, env=env, cwd=cwd)
    return p.returncode, p.stdout, p.stderr


def record(bindir):
    """What the stand-in was given, or None when it never ran."""
    path = os.path.join(bindir, "record.json")
    if not os.path.exists(path):
        return None
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def calls(rec):
    """The JSON-RPC messages the stand-in read on stdin."""
    return [json.loads(line) for line in rec["stdin"] if line.strip()]


def settings_calls(bindir):
    """Every `hylla settings` call the stand-in got, in order."""
    path = os.path.join(bindir, "settings.jsonl")
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as fh:
        return [json.loads(line) for line in fh if line.strip()]


def expect(case, got, want_code, *needles):
    code, out, err = got
    if code != want_code:
        fail(f"{case}: exit {code}, not {want_code}\nstdout: {out}\nstderr: {err}")
    for n in needles:
        if n not in err:
            fail(f"{case}: stderr lacks {n!r}: {err}")


def case(fn):
    ran.append(fn)
    return fn


TWO_CARDS = [
    {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
    {"op": "create", "card_key": "b", "column": "backlog", "title": "B", "body": "b"},
    {"op": "move", "card_key": "a", "column": "ready"},
]
ONE_CARD = [{"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"}]


@case
def refuses_without_a_lane_test_dir_and_never_runs_the_cli():
    with lane(minted=False) as (_, bindir):
        expect("no lane test dir", seed("x", batch_file(ONE_CARD)), 3, "hylla-lanetest-x",
               "does not exist")
        if record(bindir) is not None:
            fail("no lane test dir: the CLI ran anyway")


@case
def refuses_a_lane_test_dir_lanetest_did_not_mint_for_the_job():
    with lane(marker="y") as (_, bindir):
        expect("marker names y", seed("x", batch_file(ONE_CARD)), 3, "names 'y'")
        if record(bindir) is not None:
            fail("marker names y: the CLI ran anyway")


@case
def refuses_a_job_name_no_lane_test_app_can_carry():
    with lane() as (_, bindir):
        expect("Not_A_Job", seed("Not_A_Job", batch_file(ONE_CARD)), 3, "lowercase")
        if record(bindir) is not None:
            fail("Not_A_Job: the CLI ran anyway")


@case
def hands_the_cli_only_the_lane_data_dir_whatever_the_caller_says():
    """A caller pointing HYLLA_DATA_DIR at the real app's data, or storage elsewhere, reaches the
    CLI as neither: its one data dir is the lane's, and nothing else of the caller's env leaks."""
    real = os.path.join(BOX, "Library", "Application Support", "io.hylla.app")
    with lane() as (root, bindir):
        env = {**os.environ, DATA_VAR: real,
               "HYLLA_STORAGE__DB_PATH": os.path.join(real, "hylla.db"),
               "LANES_TEST_CALLER_ONLY": "leaked"}
        code, out, err = seed("x", batch_file(ONE_CARD), env=env)
        if code != 0:
            return fail(f"seed under a caller's HYLLA_DATA_DIR: exit {code}\n{out}{err}")
        rec = record(bindir)
        if rec is None:
            return fail("seed under a caller's HYLLA_DATA_DIR: the CLI never ran")
        testdir = os.path.join(root, lanetest.TESTDIR_PREFIX + "x")
        want = os.path.realpath(os.path.join(testdir, lanetest.DATA))
        if rec["env"].get(DATA_VAR) != want:
            fail(f"{DATA_VAR} reached the CLI as {rec['env'].get(DATA_VAR)!r}, not {want!r}")
        hylla = sorted(k for k in rec["env"] if k.startswith("HYLLA_"))
        if hylla != sorted([DATA_VAR, NO_REAL_VAR]):
            fail(f"the CLI got HYLLA_ vars {hylla}, not only {DATA_VAR} and {NO_REAL_VAR}")
        if "LANES_TEST_CALLER_ONLY" in rec["env"]:
            fail("a caller-only variable reached the CLI")
        if rec["argv"] != ["serve"]:
            fail(f"the CLI ran as {rec['argv']}, not `hylla serve`")
        # The serve's project is a git repository inside the lane test dir, so an attached file
        # from elsewhere is copied there, never into the caller's checkout.
        project = os.path.join(testdir, "project")
        if os.path.realpath(rec["cwd"]) != os.path.realpath(project):
            fail(f"the CLI ran in {rec['cwd']}, not the lane test dir's project {project}")
        if not os.path.isdir(os.path.join(project, ".git")):
            fail(f"the lane test dir's project {project} is not a git repository")


@case
def mints_the_project_repository_in_the_lane_test_dir_whatever_git_the_caller_points_at():
    """A git hook runs with GIT_DIR and GIT_WORK_TREE set; reaching `git init`, they would make it
    init (or re-init) that repository instead of the seed's project folder."""
    elsewhere = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="callers-git-"))
    callers = os.path.join(elsewhere, "repo.git")
    with lane() as (root, bindir):
        env = {**os.environ, "GIT_DIR": callers, "GIT_WORK_TREE": elsewhere,
               "GIT_INDEX_FILE": os.path.join(elsewhere, "index")}
        code, out, err = seed("x", batch_file(ONE_CARD), env=env)
        if code != 0:
            return fail(f"seed under a caller's GIT_DIR: exit {code}\n{out}{err}")
        project = os.path.join(root, lanetest.TESTDIR_PREFIX + "x", "project")
        if not os.path.isdir(os.path.join(project, ".git")):
            fail(f"seed under a caller's GIT_DIR: {project} is not a git repository")
        if os.listdir(elsewhere):
            fail(f"seed under a caller's GIT_DIR: git wrote in the caller's repository "
                 f"{elsewhere}: {os.listdir(elsewhere)}")
        rec = record(bindir)
        if rec is None or os.path.realpath(rec["cwd"]) != os.path.realpath(project):
            fail(f"seed under a caller's GIT_DIR: the CLI ran in "
                 f"{rec and rec['cwd']}, not {project}")


@case
def refuses_a_project_that_is_a_link_or_a_file_and_never_runs_the_cli():
    """The project folder is where attached files are copied; a link there would send the copies
    wherever it points, outside the lane test dir `release` deletes."""
    target = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="link-target-"))
    for kind in ("link", "file"):
        with lane() as (root, bindir):
            project = os.path.join(root, lanetest.TESTDIR_PREFIX + "x", "project")
            if kind == "link":
                os.symlink(target, project)
            else:
                with open(project, "w", encoding="utf-8") as fh:
                    fh.write("not a folder\n")
            expect(f"project is a {kind}", seed("x", batch_file(ONE_CARD)), 1,
                   "is not a directory; nothing was seeded")
            if record(bindir) is not None:
                fail(f"project is a {kind}: the CLI ran anyway")
            if os.listdir(target):
                fail(f"project is a {kind}: something was written through it: "
                     f"{os.listdir(target)}")


@case
def sends_the_batch_through_as_one_orchestrator_call_and_prints_card_ids():
    for shape in (TWO_CARDS, {"items": TWO_CARDS}):
        with lane() as (_, bindir):
            code, out, err = seed("x", batch_file(shape))
            label = "list" if isinstance(shape, list) else "object"
            if (code, err) != (0, ""):
                fail(f"{label} batch: exit {code}\nstdout: {out}\nstderr: {err}")
                continue
            msgs = calls(record(bindir))
            if not msgs or msgs[0].get("method") != "initialize":
                fail(f"{label} batch: the first message was not initialize: {msgs[:1]}")
            tools = [m for m in msgs if m.get("method") == "tools/call"]
            if len(tools) != 1:
                fail(f"{label} batch: {len(tools)} tools/call messages, not one")
                continue
            params = tools[0]["params"]
            if params.get("name") != "hylla_board_batch":
                fail(f"{label} batch: called {params.get('name')!r}")
            if params.get("arguments") != {"author": AUTHOR, "items": TWO_CARDS}:
                fail(f"{label} batch: arguments {params.get('arguments')}")
            cards = [line.split(None, 1)[1] for line in out.splitlines()
                     if line.startswith("card ")]
            if cards != ["a", "b"]:
                fail(f"{label} batch: printed cards {cards}, not ['a', 'b']: {out}")


@case
def attach_lands_with_the_cards_as_one_item_of_absolute_paths():
    shots = tempfile.mkdtemp(dir=BOX, prefix="shots-")
    for name in ("one.png", "two.png"):
        with open(os.path.join(shots, name), "wb") as fh:
            fh.write(b"\x89PNG\r\n\x1a\n")
    want_paths = [os.path.join(shots, "one.png"), os.path.join(shots, "two.png")]
    with lane() as (_, bindir):
        code, out, err = seed("x", batch_file(ONE_CARD), "--attach", "one.png", "--attach",
                              "two.png", cwd=shots)
        if code != 0:
            return fail(f"attach to the one created card: exit {code}\n{out}{err}")
        items = [m for m in calls(record(bindir))
                 if m.get("method") == "tools/call"][0]["params"]["arguments"]["items"]
        if items != ONE_CARD + [{"op": "attach", "card_key": "a", "paths": want_paths}]:
            fail(f"attach: sent items {items}")
    with lane() as (_, bindir):
        code, out, err = seed("x", batch_file(TWO_CARDS), "--attach", want_paths[0],
                              "--attach-card", "b")
        if code != 0:
            return fail(f"attach with --attach-card b: exit {code}\n{out}{err}")
        items = [m for m in calls(record(bindir))
                 if m.get("method") == "tools/call"][0]["params"]["arguments"]["items"]
        if items[-1] != {"op": "attach", "card_key": "b", "paths": want_paths[:1]}:
            fail(f"attach with --attach-card b: last item {items[-1]}")
    for batch, label in ((TWO_CARDS, "two cards"),
                         ([{"op": "create", "column": "backlog", "title": "A", "body": "a"}],
                          "a card with no key")):
        with lane() as (_, bindir):
            expect(f"attach onto {label} with no --attach-card",
                   seed("x", batch_file(batch), "--attach", want_paths[0]), 1, "--attach-card")
            if record(bindir) is not None:
                fail(f"attach onto {label}: the CLI ran anyway")
    with lane() as (_, bindir):
        expect("--attach-card with no --attach",
               seed("x", batch_file(ONE_CARD), "--attach-card", "a"), 2, "--attach")
        if record(bindir) is not None:
            fail("--attach-card with no --attach: the CLI ran anyway")


@case
def reports_every_server_failure_with_its_message():
    for mode, needles in (
            ("rpc-error", ("column `nope` is not declared", "column-undeclared", "item 1")),
            ("is-error", ("store unavailable: disk full",)),
            ("die", ("exit 2", "fatal: cannot open work.db")),
            ("init-error", ("initialize", "settings.db is locked"))):
        with lane(mode=mode):
            got = seed("x", batch_file(TWO_CARDS))
            expect(f"server {mode}", got, 1, *needles)
            if "card " in got[1]:
                fail(f"server {mode}: printed a card anyway: {got[1]}")


@case
def names_a_lane_cli_older_than_the_lane_data_and_says_how_to_fix_it():
    """The settings.db schema refusal, at startup or as an answer: refused (exit 3), saying the
    lane CLI is older than the data and to run `lanes.py cli <job>` first, with both versions."""
    for mode in ("schema-exit", "schema-rpc"):
        with lane(mode=mode):
            got = seed("x", batch_file(ONE_CARD))
            expect(f"server {mode}", got, 3, "run `lanes.py cli x` first", "schema version 47",
                   "reads up to 45")
            if "card " in got[1]:
                fail(f"server {mode}: printed a card anyway: {got[1]}")


@case
def refuses_a_malformed_batch_before_running_the_cli():
    for content, needle in (("not json", "not JSON"), ([], "no items"), ({"items": []}, "no items"),
                            ([1], "item 0"), ({"items": {}}, "list"),
                            ({"author": "someone", "items": ONE_CARD}, "author"),
                            ([{"card_key": "a"}], "op")):
        with lane() as (_, bindir):
            expect(f"batch {content!r}", seed("x", batch_file(content)), 1, needle)
            if record(bindir) is not None:
                fail(f"batch {content!r}: the CLI ran anyway")
    with lane():
        expect("missing batch file", seed("x", os.path.join(BOX, "no-such-batch.json")), 1,
               "no-such-batch.json")


@case
def refuses_when_the_lane_cli_is_not_built():
    with lane(cli=None):
        expect("no lane CLI", seed("x", batch_file(ONE_CARD)), 1, "lanes.py cli x")


# What the Rust suites declare before a serve (hylla-test-support `embed_content_rows`): a serve
# refuses a data dir that declares no embedding model, and a lane test app's data declares its own.
# The provider is unreachable on purpose; no board write embeds anything.
EMBED_ROWS = (
    ("models.embed_content", {"model": "fixture/text-embedding-fixture", "embedding_dim": 8,
                              "max_input_tokens": 32768, "margin": 0, "tokenizer": "cl100k_base",
                              "fallback_policy": "split"}),
    ("providers.fixture", {"base_url": "http://127.0.0.1:1/v1", "auth_mode": "none",
                           "timeout_ms": 30000, "connect_timeout_ms": 5000}),
)


@case
def declares_the_unreachable_embedding_route_in_a_fresh_lanes_data_only():
    """A fresh lane app's data declares no embedding model, and `hylla serve` refuses such data.
    The verb asks the lane CLI, then declares EMBED_ROWS through `hylla settings set` under the
    same scrubbed env and lane data dir as the serve, says so, and only then serves."""
    with lane() as (root, bindir):
        code, out, err = seed("x", batch_file(ONE_CARD))
        if code != 0:
            return fail(f"seed on a fresh lane: exit {code}\nstdout: {out}\nstderr: {err}")
        got = settings_calls(bindir)
        argvs = [c["argv"][:4] if c["argv"][:1] == ["--json"] else c["argv"][:3] for c in got]
        want = [["--json", "settings", "get", "models.embed_content"],
                ["settings", "set", "models.embed_content"],
                ["settings", "set", "providers.fixture"]]
        if argvs != want:
            return fail(f"fresh lane: settings calls {argvs}, not {want}")
        rows = [(c["argv"][2], json.loads(c["argv"][3])) for c in got[1:]]
        if rows != [(k, v) for k, v in EMBED_ROWS]:
            fail(f"fresh lane: declared {rows}, not {EMBED_ROWS}")
        testdir = os.path.join(root, lanetest.TESTDIR_PREFIX + "x")
        data = os.path.realpath(os.path.join(testdir, lanetest.DATA))
        for c in got:
            hylla = sorted(k for k in c["env"] if k.startswith("HYLLA_"))
            if c["env"].get(DATA_VAR) != data or hylla != sorted([DATA_VAR, NO_REAL_VAR]):
                fail(f"settings call {c['argv'][:3]} ran under HYLLA_ vars {hylla} with "
                     f"{DATA_VAR}={c['env'].get(DATA_VAR)!r}, not only the lane's {data}")
            if os.path.realpath(c["cwd"]) != os.path.realpath(testdir):
                fail(f"settings call {c['argv'][:3]} ran in {c['cwd']}, not {testdir}")
        if record(bindir) is None:
            fail("fresh lane: the serve never ran after the declaration")
        for needle in ("declared models.embed_content", "http://127.0.0.1:1/v1", data):
            if needle not in out:
                fail(f"fresh lane: stdout does not say what it declared ({needle!r}): {out}")


@case
def keeps_an_embedding_route_the_lane_already_declares():
    with lane(mode="declared") as (_, bindir):
        code, out, err = seed("x", batch_file(ONE_CARD))
        if code != 0:
            return fail(f"seed on a declared lane: exit {code}\nstdout: {out}\nstderr: {err}")
        sets = [c["argv"] for c in settings_calls(bindir) if c["argv"][:2] == ["settings", "set"]]
        if sets:
            fail(f"a lane that declares its own embedding route was overwritten: {sets}")
        if "declared models.embed_content" in out:
            fail(f"a declared lane: said it declared a route: {out}")
        if record(bindir) is None:
            fail("a declared lane: the serve never ran")


@case
def a_refused_declaration_stops_before_the_serve():
    with lane(mode="set-refused") as (_, bindir):
        expect("declaration refused", seed("x", batch_file(ONE_CARD)), 1,
               "settings set models.embed_content", "providers.fixture.timeout_ms")
        if record(bindir) is not None:
            fail("declaration refused: the serve ran anyway")


@case
def reads_a_relative_batch_from_the_lane_test_dir():
    """The seed file lives in `hylla-lanetest-<job>/`, which `release` deletes with the rest of the
    lane's test data; a relative path is read there whatever the caller's working dir."""
    with lane() as (root, bindir):
        testdir = os.path.join(root, lanetest.TESTDIR_PREFIX + "x")
        with open(os.path.join(testdir, "seed.json"), "w", encoding="utf-8") as fh:
            json.dump(ONE_CARD, fh)
        elsewhere = tempfile.mkdtemp(dir=BOX, prefix="cwd-")
        code, out, err = seed("x", "seed.json", cwd=elsewhere)
        if code != 0:
            return fail(f"relative batch in the lane test dir: exit {code}\n{out}{err}")
        tools = [m for m in calls(record(bindir)) if m.get("method") == "tools/call"]
        if not tools or tools[0]["params"]["arguments"]["items"] != ONE_CARD:
            fail(f"relative batch: sent {tools}")
        expect("relative batch absent from the lane test dir",
               seed("x", "no-such-seed.json", cwd=elsewhere), 1,
               os.path.join(testdir, "no-such-seed.json"))


def declare_embedding(exe, data, rows=EMBED_ROWS):
    """`hylla settings set` each of `rows` into `data`, under the same scrubbed env the verb
    gives the CLI. Returns an error string, or None."""
    env = {k: os.environ[k] for k in ("PATH", "HOME", "TMPDIR") if k in os.environ}
    env.update({DATA_VAR: data, NO_REAL_VAR: "1"})
    for key, row in rows:
        p = subprocess.run([exe, "settings", "set", key, json.dumps(row)], capture_output=True,
                           text=True, timeout=120, env=env, cwd=os.path.dirname(data))
        if p.returncode:
            return f"hylla settings set {key}: exit {p.returncode}: {p.stderr.strip()[-2000:]}"
    return None


def embedding_dim(exe, data):
    """(value, source) of models.embed_content.embedding_dim in `data`, read by the real CLI, or
    None when it declares none."""
    env = {k: os.environ[k] for k in ("PATH", "HOME", "TMPDIR") if k in os.environ}
    env.update({DATA_VAR: data, NO_REAL_VAR: "1"})
    p = subprocess.run([exe, "--json", "settings", "get", "models.embed_content"],
                       capture_output=True, text=True, timeout=120, env=env,
                       stdin=subprocess.DEVNULL)
    if p.returncode:
        return f"settings get: exit {p.returncode}: {p.stderr.strip()[-2000:]}"
    for f in json.loads(p.stdout).get("fields") or []:
        if f.get("key") == "models.embed_content.embedding_dim":
            return f.get("value"), f.get("source")
    return None


@case
def the_real_cli_keeps_an_embedding_route_the_lane_already_declares():
    exe = real_cli()
    if exe is None:
        print(f"SKIP the real-CLI declared-lane tier: no {REAL_CLI_GLOB} built and no "
              f"{REAL_CLI_VAR}")
        return
    with lane(cli=exe) as (root, _):
        data = os.path.join(root, lanetest.TESTDIR_PREFIX + "x", lanetest.DATA)
        if embedding_dim(exe, data) is not None:
            return fail(f"control: fresh lane data already declares {embedding_dim(exe, data)}")
        own = ((EMBED_ROWS[0][0], {**EMBED_ROWS[0][1], "embedding_dim": 16}), EMBED_ROWS[1])
        why = declare_embedding(exe, data, own)
        if why:
            return fail(f"real CLI, the lane's own route: {why}")
        code, out, err = seed("x", batch_file(ONE_CARD))
        if code != 0:
            return fail(f"real CLI on a declared lane: exit {code}\nstdout: {out}\nstderr: {err}")
        if embedding_dim(exe, data) != (16, "settings:models.embed_content"):
            fail(f"real CLI: the lane's own route was replaced: {embedding_dim(exe, data)}")
        if "declared models.embed_content" in out:
            fail(f"real CLI on a declared lane: said it declared a route: {out}")


def real_cli():
    """The real lane CLI this run uses: the one REAL_CLI_VAR names, else this checkout's own build
    (CARGO_TARGET_DIR, as the gate passes it), else the newest built. Another lane's CLI carries
    that lane's unlanded behaviour, so it is the last resort."""
    named = os.environ.get(REAL_CLI_VAR)
    if named:
        return named
    target = os.environ.get("CARGO_TARGET_DIR")
    own = os.path.join(target, "debug", "hylla") if target else None
    if own and os.access(own, os.X_OK):
        return own
    built = [p for p in glob.glob(REAL_CLI_GLOB) if os.access(p, os.X_OK)]
    return max(built, key=os.path.getmtime) if built else None


@case
def the_real_cli_lands_the_batch_in_the_lane_data_and_reports_its_refusals():
    exe = real_cli()
    if exe is None:
        print(f"SKIP the real-CLI tier: no {REAL_CLI_GLOB} built and no {REAL_CLI_VAR}")
        return
    print(f"real-CLI tier: {exe}")
    batch = [{"op": "create", "card_key": "seed-a", "column": "backlog", "title": "Seed A",
              "body": "a"},
             {"op": "create", "card_key": "seed-b", "column": "backlog", "title": "Seed B",
              "body": "b", "parent_card_key": "seed-a"},
             {"op": "comment", "card_key": "seed-a", "body": "seeded"}]
    with lane(cli=exe) as (root, _):
        env = {**os.environ, DATA_VAR: os.path.join(BOX, "not-the-lane")}
        data = os.path.join(root, lanetest.TESTDIR_PREFIX + "x", lanetest.DATA)
        # A fresh lane's data declares no embedding model; the verb declares the unreachable route
        # there, so the serve starts and the board write lands.
        code, out, err = seed("x", batch_file(batch), env=env)
        if code != 0:
            return fail(f"real CLI on fresh lane data: exit {code}\nstdout: {out}\nstderr: {err}")
        dim = embedding_dim(exe, data)
        if dim != (8, "settings:models.embed_content"):
            fail(f"real CLI: the lane data's declared embedding is {dim}, not the route EMBED_ROWS "
                 "names")
        cards = [line.split(None, 1)[1] for line in out.splitlines() if line.startswith("card ")]
        if cards != ["seed-a", "seed-b"]:
            fail(f"real CLI printed cards {cards}: {out}")
        if not os.listdir(data):
            fail(f"real CLI: nothing was written under the lane data {data}")
        if os.path.exists(env[DATA_VAR]):
            fail(f"real CLI: the caller's {DATA_VAR} {env[DATA_VAR]} was created")
        # Run again, the same keys: refused, so the first run's cards persisted in the lane data.
        expect("real CLI, same keys again", seed("x", batch_file(batch[:1]), env=env), 1,
               "already-exists")
        expect("real CLI, undeclared column",
               seed("x", batch_file([{"op": "move", "card_key": "seed-a", "column": "nope"}])),
               1, "column-undeclared")
        shot = os.path.join(BOX, "real-shot.png")
        with open(shot, "wb") as fh:
            fh.write(b"\x89PNG\r\n\x1a\nbody")
        code, out, err = seed("x", batch_file([{"op": "create", "card_key": "seed-c",
                                                "column": "backlog", "title": "C", "body": "c"}]),
                              "--attach", shot)
        if code != 0 or "card seed-c" not in out or "landed 2 item(s)" not in out:
            fail(f"real CLI, create + attach: exit {code}\nstdout: {out}\nstderr: {err}")
        # The shot is outside the seed's project, so it is copied into the project inside the
        # lane test dir, where release deletes it, never linked where it lies.
        copies = os.path.join(os.path.dirname(data), "project", ".hylla", "attachments")
        landed = os.listdir(copies) if os.path.isdir(copies) else []
        if len(landed) != 1:
            fail(f"real CLI, create + attach: {copies} holds {landed}, not the one copy")
        else:
            with open(os.path.join(copies, landed[0]), "rb") as fh:
                if fh.read() != b"\x89PNG\r\n\x1a\nbody":
                    fail(f"real CLI, create + attach: the copy {landed[0]} differs from the shot")
        # A file that is not there refuses the whole batch, naming the attach item, and the card
        # the same batch would create does not land.
        missing = os.path.join(BOX, "no-such-shot.png")
        expect("real CLI, attach a missing file",
               seed("x", batch_file([{"op": "create", "card_key": "seed-d", "column": "backlog",
                                      "title": "D", "body": "d"}]), "--attach", missing),
               1, "attachment-invalid", "(item 1)")
        expect("real CLI, the refused batch wrote nothing",
               seed("x", batch_file([{"op": "move", "card_key": "seed-d",
                                      "column": "ready"}])), 1, "card-not-found")
    # Data a newer build wrote: the real refusal, in the real wording, names the fix.
    with lane(cli=exe) as (root, _):
        db = os.path.join(root, lanetest.TESTDIR_PREFIX + "x", lanetest.DATA, "settings.db")
        conn = sqlite3.connect(db)
        conn.execute("PRAGMA user_version = 9999")
        conn.commit()
        conn.close()
        expect("real CLI, settings.db from a newer build", seed("x", batch_file(batch)), 3,
               "run `lanes.py cli x` first", "schema version 9999")


def main():
    for fn in ran:
        try:
            fn()
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{fn.__name__} crashed: {type(e).__name__}: {e}")
    for f in failures:
        print(f)
    print(f"lanes_board_seed: {len(ran)} case(s), {len(failures)} failure(s)")
    return 1 if failures or not ran else 0


if __name__ == "__main__":
    sys.exit(main())
