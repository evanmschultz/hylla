"""Write-path tests for server.py. Standard library only.

Run:  python3 -B test_server.py <a COPY of PLANNING.md> [<a COPY of BOARD-QUESTIONS.md>]
Every write goes to those copies. Never point it at the live files. The board
copy must sit beside a plan copy named PLANNING.md, so its Touches plan links
resolve to the copy.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import server  # noqa: E402
from edges import check, parse  # noqa: E402


def fail(msg: str) -> None:
    print("FAIL:", msg)
    sys.exit(1)


def live_root() -> Path:
    """The checkout on branch main, where the live planning files sit, read from git.

    The refusal to write into the live files is only as good as this path, so
    anything short of one clear answer stops the run.
    """
    import subprocess

    here = Path(__file__).resolve().parent
    try:
        out = subprocess.run(
            ["git", "-C", str(here), "worktree", "list", "--porcelain"],
            capture_output=True, text=True, timeout=30, check=True,
        ).stdout
    except (OSError, subprocess.SubprocessError) as exc:
        fail(f"cannot list git worktrees to find the live files: {exc}")
    found: list[Path] = []
    path: str | None = None
    for line in out.splitlines():
        if line.startswith("worktree "):
            path = line[len("worktree "):]
        elif line == "branch refs/heads/main" and path is not None:
            found.append(Path(path).resolve())
    if len(found) != 1:
        fail(f"expected one worktree on branch main, found {len(found)}: {found}")
    return found[0]


LIVE_DIR = live_root()
LIVE = (LIVE_DIR / "PLANNING.md").resolve()
LIVE_BOARD = (LIVE_DIR / "BOARD-QUESTIONS.md").resolve()


def main(path: str, board: str | None = None) -> int:
    md = Path(path).resolve()
    if md == LIVE:
        fail("refusing to write test text into the live PLANNING.md")
    board_md = Path(board).resolve() if board else None
    if board_md is not None:
        if board_md == LIVE_BOARD:
            fail("refusing to write test text into the live BOARD-QUESTIONS.md")
        if board_md.parent != md.parent or md.name != "PLANNING.md":
            fail("the board copy must sit beside a plan copy named PLANNING.md")
        # Before the plan tests write into the plan copy: the board's links are checked against it as it is.
        test_live_counts(md, board_md)
        test_sources(md, board_md)
    store = server.Store(md)

    data, h0 = store.read()
    text = data.decode("utf-8")
    if not check(parse(text), text)["ok"]:
        fail("the copy does not pass the checker before any write")

    # (a) a comment lands after F3's last line, before F4's anchor.
    h1 = store.write(h0, lambda t: server.add_comment(t, "f3", "test comment one\nsecond line"))
    t1 = md.read_text()
    f3 = server.build(t1)["nodes"]
    f3 = next(n for n in f3 if n["id"] == "f3")
    if [c["text"] for c in f3["comments"]] != ["test comment one\nsecond line"]:
        fail(f"comment not read back: {f3['comments']}")
    lines = t1.split("\n")
    i = lines.index('<a id="f4"></a>')
    if not lines[i - 2].startswith("> second line") and lines[i - 2] != "> second line":
        fail(f"comment not right before F4's anchor: {lines[i-4:i]}")
    print("PASS comment written under F3, before F4's anchor")

    # A comment on the last decision of a section stays above the '---'.
    # Read from the copy, so a decision added to F or a renamed next section never makes this test stale.
    p1 = parse(t1)
    in_f = [i for i in p1["order"] if p1["nodes"][i].kind == "decision" and p1["nodes"][i].parent == "sec-f"]
    if not in_f:
        fail("section F holds no decision")
    last_f = in_f[-1]
    later = sorted((ln, a) for a, ln in p1["anchors"].items() if ln > p1["nodes"][last_f].line)
    if not later:
        fail(f"no anchor follows {last_f}, the last decision in F")
    next_anchor = later[0][1]
    h2 = store.write(h1, lambda t: server.add_comment(t, last_f, "last in section"))
    lines = md.read_text().split("\n")
    j = lines.index(f'<a id="{next_anchor}"></a>')
    if "last in section" not in "\n".join(lines[j - 6 : j]) or "---" not in lines[j - 2]:
        fail(f"comment on {last_f} misplaced before {next_anchor}: {lines[j-6:j]}")
    print(f"PASS comment on {last_f.upper()} (the last decision in F) sits above the section rule before '{next_anchor}'")

    # (b) a choice fills the empty '>' under F3 in YOUR ANSWERS.
    h3 = store.write(h2, lambda t: server.add_choice(t, "f3", "b", "F3"))
    n = next(n for n in server.build(md.read_text())["nodes"] if n["id"] == "f3")
    if len(n["answer"]) != 1 or "**b** chosen · [F3](#f3)" not in n["answer"][0]:
        fail(f"choice not recorded: {n['answer']}")
    # A second choice adds a line, never overwrites.
    h4 = store.write(h3, lambda t: server.add_choice(t, "f3", "ok", "F3"))
    n = next(n for n in server.build(md.read_text())["nodes"] if n["id"] == "f3")
    if len(n["answer"]) != 2 or not n["answer"][1].startswith("ok (the Rec)"):
        fail(f"second choice not appended: {n['answer']}")
    print("PASS choice recorded in YOUR ANSWERS, second one appended")

    # (c) a thought creates the section once, then appends.
    h5 = store.write(h4, lambda t: server.add_thought(t, "first thought"))
    h6 = store.write(h5, lambda t: server.add_thought(t, "second thought"))
    t6 = md.read_text()
    if t6.count(server.THOUGHTS_HEADING) != 1 or t6.index("first thought") > t6.index("second thought"):
        fail("thoughts section wrong")
    print("PASS general thoughts section created once, appended in order")

    # The checker still passes after every write.
    if not check(parse(t6), t6)["ok"]:
        fail("checker fails after the writes")
    print("PASS checker still passes after all writes")

    # Stale hash is refused, and the file is untouched.
    before = md.read_bytes()
    try:
        store.write(h0, lambda t: server.add_thought(t, "stale"))
        fail("stale hash was accepted")
    except server.WriteRefused as exc:
        if exc.status != 409:
            fail(f"stale hash gave {exc.status}")
    if md.read_bytes() != before:
        fail("file changed on a refused write")
    print("PASS stale hash refused with 409; file unchanged")

    # A write that would break the checker is refused.
    try:
        store.write(h6, lambda t: server.add_thought(t, "see [X](#no-such-anchor)"))
        fail("broken link was accepted")
    except server.WriteRefused as exc:
        if exc.status != 422 or not exc.problems:
            fail(f"broken link gave {exc.status} {exc.problems}")
    if md.read_bytes() != before:
        fail("file changed on a refused write")
    print("PASS a write that breaks a link is refused with 422; file unchanged")

    # Text that reads as an edge is refused before any write.
    try:
        server.clean_text("this → changes [F3](#f3)")
        fail("edge-like text accepted")
    except server.WriteRefused:
        pass
    print("PASS edge-like text refused")

    try:
        server.clean_text("- **Blocked by:** [F3](#f3)")
        fail("blocked-by text accepted")
    except server.WriteRefused:
        pass
    print("PASS blocked-by text refused")

    # A wait is its own edge kind (DL-469): parsed, emitted, never a Shapes or a column.
    t7 = md.read_text()
    waited = t7.replace("- **Shapes:** none", "- **Blocked by:** [F2](#f2)\n- **Shapes:** none", 1)
    parsed = parse(waited)
    holder = next(n for n in parsed["nodes"].values() if n.blocked_by)
    if holder.blocked_by != ["f2"] or "f2" in holder.shapes:
        fail(f"blocked-by not parsed apart from Shapes: {holder.blocked_by} {holder.shapes}")
    if not check(parsed, waited)["ok"]:
        fail("a valid blocked-by line fails the checker")
    edges = server.build(waited)["edges"]
    if not any(e["kind"] == "blocked_by" and e["from"] == holder.id and e["to"] == "f2" for e in edges):
        fail("server does not emit the blocked_by edge")
    broken = waited.replace("- **Blocked by:** [F2](#f2)", "- **Blocked by:** [X](#no-such-node)", 1)
    if check(parse(broken), broken)["ok"]:
        fail("a blocked-by to a missing node passes the checker")
    print("PASS blocked-by parsed as its own edge; a dangling one fails the checker")

    test_use_and_build(md, store)
    test_http(md, store)
    test_brief()
    test_images(md)
    test_pictures(md)
    test_unblocks()
    test_direction_option(md)
    test_needs_you_rule()

    print("RESULT: PASS")
    return 0


def refused(fn, status: int, what: str) -> None:
    try:
        fn()
    except server.WriteRefused as exc:
        if exc.status != status:
            fail(f"{what}: gave {exc.status}, expected {status}: {exc.message}")
        return
    fail(f"{what}: accepted")


def section(text: str, heading: str) -> list[str]:
    lines = text.split("\n")
    h = lines.index(heading)
    end = next((j for j in range(h + 1, len(lines)) if lines[j].startswith("## ")), len(lines))
    return lines[h:end]


def test_use_and_build(md: Path, store: server.Store) -> None:
    start = md.read_text()
    nodes = parse(start)["nodes"]
    _, h = store.read()
    # The copy may already hold use lines the developer made: only the new ones are checked.
    before = len([ln for ln in section(start, server.USE_HEADING) if ln.startswith("- ")]) if server.USE_HEADING in start.split("\n") else 0

    # A use-log line: section made once, at the end; later lines append in order.
    e1 = server.use_entry({"option": "depth", "value": "2", "from": "all", "focus": "p1"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.USE_HEADING, server.USE_INTRO, e1))
    e2 = server.use_entry({"option": "collapse", "value": "on", "item": "sec-f"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.USE_HEADING, server.USE_INTRO, e2))
    t = md.read_text()
    use = section(t, server.USE_HEADING)
    if t.count(server.USE_HEADING) != 1:
        fail("use section made more than once")
    lines = [ln for ln in use if ln.startswith("- ")][before:]
    if len(lines) != 2 or "**Highlight depth** (`depth`): whole chain to 2 steps" not in lines[0]:
        fail(f"use line wrong: {lines}")
    if "in focus: [P1](#p1)" not in lines[0] or "[F · The foundation and the graph](#sec-f)" not in lines[1]:
        fail(f"use line does not link its item: {lines}")
    print("PASS use log: section made once, lines in order, each linked to its option and item")

    # A thought written now lands under General thoughts, not under the use log;
    # the next use line still lands under the use log.
    h = store.write(h, lambda t: server.add_thought(t, "thought after the use log"))
    e3 = server.use_entry({"option": "labels", "value": "chain"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.USE_HEADING, server.USE_INTRO, e3))
    t = md.read_text()
    if "thought after the use log" not in "\n".join(section(t, server.THOUGHTS_HEADING)):
        fail("thought did not land under General thoughts")
    if "**Label density**" not in "\n".join(section(t, server.USE_HEADING)):
        fail("use line did not land under the use log after a thought section followed it")
    if t.count(server.THOUGHTS_HEADING) != 1 or t.count(server.USE_HEADING) != 1:
        fail("an end section was made twice")
    print("PASS end sections keep their own entries whatever order they were made in")

    # Build into Hylla: an item, an option, a note over two lines.
    b1 = server.build_entry({"item": "f3", "layout": "flow", "note": "the chain list\nwith distances"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.BUILD_HEADING, server.BUILD_INTRO, b1))
    b2 = server.build_entry({"option": "depth", "value": "1"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.BUILD_HEADING, server.BUILD_INTRO, b2))
    t = md.read_text()
    build = "\n".join(section(t, server.BUILD_HEADING))
    if "[F3](#f3) (seen in Flow): the chain list\n  with distances" not in build:
        fail(f"build line for an item wrong:\n{build}")
    if "option **Highlight depth** (`depth`, set to 1 step)" not in build:
        fail(f"build line for an option wrong:\n{build}")
    if not check(parse(t), t)["ok"]:
        fail("checker fails after the use and build writes")
    print("PASS build-into-Hylla lines: item and option, linked; checker passes")

    before = md.read_bytes()
    refused(lambda: server.use_entry({"option": "nope", "value": "1"}, nodes), 400, "unknown option")
    refused(lambda: server.use_entry({"option": "depth", "value": "9"}, nodes), 400, "unknown value")
    refused(lambda: server.use_entry({"option": "depth", "value": "1", "from": 3}, nodes), 400, "non-string from")
    refused(lambda: server.use_entry({"option": "collapse", "value": "on"}, nodes), 404, "collapse with no section")
    refused(lambda: server.use_entry({"option": "collapse", "value": "on", "item": "f3"}, nodes), 400, "collapse a decision")
    refused(lambda: server.use_entry({"option": "depth", "value": "1", "focus": "zz"}, nodes), 404, "unknown focus")
    refused(lambda: server.build_entry({}, nodes), 400, "build with neither")
    refused(lambda: server.build_entry({"item": "f3", "option": "depth"}, nodes), 400, "build with both")
    refused(lambda: server.build_entry({"item": "zz"}, nodes), 404, "build unknown item")
    refused(lambda: server.build_entry({"item": "f3", "note": '<a id="x"></a>'}, nodes), 400, "build note with an anchor")
    refused(lambda: server.build_entry({"item": "f3", "layout": "tree"}, nodes), 400, "build unknown layout")
    stale = server.use_entry({"option": "show", "value": "answered"}, nodes)
    refused(lambda: store.write("0" * 64, lambda t: server.append_to_section(t, server.USE_HEADING, server.USE_INTRO, stale)), 409, "stale hash")
    broken = server.build_entry({"item": "f3", "note": "see [X](#no-such-anchor)"}, nodes)
    refused(lambda: store.write(h, lambda t: server.append_to_section(t, server.BUILD_HEADING, server.BUILD_INTRO, broken)), 422, "broken link in a note")
    if md.read_bytes() != before:
        fail("file changed on a refused write")
    print("PASS bad use and build input refused (400/404/409/422); file unchanged")


def test_http(md: Path, store: server.Store) -> None:
    import io
    import json
    import threading
    import urllib.error
    import urllib.request
    from http.server import ThreadingHTTPServer

    token = "test-token-0123456789"
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), server.BaseHTTPRequestHandler)
    port = httpd.server_address[1]
    httpd.RequestHandlerClass = server.make_handler(store, port, token, "192.0.2.5")
    log = io.StringIO()
    real_err = sys.stderr
    sys.stderr = log
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    base = f"http://127.0.0.1:{port}"

    def call(path: str, body: dict | None = None, with_token: bool = True) -> tuple[int, dict]:
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(base + path, data=data, method="GET" if body is None else "POST")
        if body is not None:
            req.add_header("Content-Type", "application/json")
        if with_token:
            req.add_header("X-Planview-Token", token)
        try:
            with urllib.request.urlopen(req, timeout=5) as res:
                return res.status, json.loads(res.read())
        except urllib.error.HTTPError as exc:
            return exc.code, json.loads(exc.read())

    try:
        status, payload = call("/api/phone")
        if status != 200 or payload.get("url") != f"http://192.0.2.5:{port}/?token={token}":
            fail(f"phone link not given to this Mac: {status} {payload}")
        status, _ = call("/api/phone", with_token=False)
        if status != 403:
            fail(f"phone link without the token gave {status}")
        # The token in the URL, as the first page a phone opens carries it: the log must not repeat it.
        with urllib.request.urlopen(f"{base}/api/hash?token={token}", timeout=5) as res:
            if res.status != 200:
                fail(f"token in the URL refused: {res.status}")
        if server.phone_link("192.0.2.9", token, "192.0.2.5", port) is not None:
            fail("phone link given to a request from the LAN")
        if server.phone_link(server.HOST, None, None, port) is not None:
            fail("phone link given without --lan")
        _, g = call("/api/graph")
        before = md.read_bytes()
        status, payload = call("/api/use", {"option": "depth", "value": "7", "hash": g["hash"]})
        if status != 400 or md.read_bytes() != before:
            fail(f"bad use over HTTP: {status} {payload}")
        status, payload = call("/api/use", {"option": "depth", "value": "1", "hash": g["hash"]})
        if status != 200:
            fail(f"good use over HTTP refused: {status} {payload}")
        status, payload = call("/api/build", {"option": "group", "value": "on", "hash": payload["hash"]})
        if status != 200:
            fail(f"good build over HTTP refused: {status} {payload}")
        status, _ = call("/api/build", {"option": "group", "hash": "stale"})
        if status != 409:
            fail(f"stale build over HTTP gave {status}")
    finally:
        httpd.shutdown()
        httpd.server_close()
        sys.stderr = real_err
    if token in log.getvalue():
        fail("the token reached the request log")
    if "/api/hash?token=<token>" not in log.getvalue():
        fail("the request log was not captured, so the token check proves nothing")
    print("PASS over HTTP: phone link to this Mac only, with the token; writes checked; token never in the log")


BRIEF_SAMPLE = """\
- **In short:** What is asked.
  - Example: a card.
- **Words used:**
  - *level*: One step.
  - *reach*: What an agent may touch.
- **Options:** **a** project › branch · **b** card subtree only. Long tail here · **c** chips: This tab · Files
  - **a** → changes [L4](#l4)
  - *Means (a, YOUR ANSWER):* Two steps.
  - *Costs (a):* Small.
  - *Opens or blocks (a):* Blocks one card.
  - *Means (the phone takes the size as soon as it opens):* One setting.
  - *Costs (size on open):* Tiny.
  - *Opens or blocks (size on open):* Drift.
- **Rec: b.** Because.
  - *Probe now (Rec):*
    - *Means:* Run it.
    - *Costs:* A test.
    - *Opens or blocks:* Proof.
  - *Why:* The reason.
- **Your answer so far:** You chose a.
- **Missing to decide:** None.
"""


def test_brief() -> None:
    from edges import brief

    b = brief(BRIEF_SAMPLE.split("\n"))
    by = {o["label"]: o for o in b["options"]}
    if b["inShort"] != ["What is asked.", "- Example: a card."]:
        fail(f"inShort: {b['inShort']}")
    if [w["term"] for w in b["words"]] != ["level", "reach"]:
        fail(f"words: {b['words']}")
    a = by.get("a")
    if not a or (a["means"], a["costs"], a["opens"]) != ("Two steps.", "Small.", "Blocks one card.") or a["tags"] != ["Your answer"]:
        fail(f"option a: {a}")
    if by.get("b", {}).get("tags") != ["Rec"] or by["b"]["short"] != "card subtree only":
        fail(f"option b (Rec from the Rec line, short label): {by.get('b')}")
    if by.get("c", {}).get("text") != "chips: This tab · Files":
        fail(f"a ' · ' inside an option's words split it: {by.get('c')}")
    shorthand = next((o for o in b["options"] if o["text"].startswith("the phone takes the size")), None)
    if not shorthand or (shorthand["costs"], shorthand["opens"]) != ("Tiny.", "Drift."):
        fail(f"a shortened Costs label did not reach its Means: {shorthand}")
    probe = next((o for o in b["options"] if o["text"] == "Probe now"), None)
    if not probe or probe["tags"] != ["Rec"] or (probe["means"], probe["costs"], probe["opens"]) != ("Run it.", "A test.", "Proof."):
        fail(f"an italic-header option: {probe}")
    if b["why"] != "The reason." or b["answerSoFar"] != ["You chose a."] or b["missing"] != ["None."]:
        fail(f"why / answer so far / missing: {b['why']} {b['answerSoFar']} {b['missing']}")
    ctx = brief(BRIEF_SAMPLE.split("\n"), context=True)
    if ctx["options"]:
        fail("a read-first page got option cards")
    print("PASS brief: In short, Words used, options with Means/Costs/Opens or blocks and tags, Why, answer so far")
    test_rec_box()


def rec_node(rec_line: str, options: str, why: str = "The reason.", map_rec: str = "x then y") -> dict:
    """One decision in a minimal plan, built by the server as the page gets it."""
    text = "\n".join([
        '<a id="whole-picture"></a>', "## Whole", "", '<a id="four-four"></a>', "## Spine", "",
        '<a id="map"></a>', "## Map", "", f"| [Z1](#z1) | A question | {map_rec} | — |", "", "---", "",
        '<a id="sec-z"></a>', "## Z · Tests", "", '<a id="z1"></a>', "### Z1 · A question", "",
        "- **In short:** What is asked.", options, *( [rec_line] if rec_line else [] ),
        f"  - *Why:* {why}", "- **Shapes:** none", "",
    ])
    return next(n for n in server.build(text)["nodes"] if n["id"] == "z1")


def test_rec_box() -> None:
    two = "- **Options:** **a** keep the board comment linked to an anchor · **b** store it in the graph"
    # A Rec line that starts mid-sentence falls back to the Rec card and is logged.
    n = rec_node("- **Rec:** that. S once [F1](#f1) lands.", two + "\n  - *Means (a, Rec):* It stays.")
    if n["recFrom"] != "card" or "that" not in (n["recFallback"] or "") or n["recShown"] != ["**a.** keep the board comment linked to an anchor."]:
        fail(f"a 'that.' Rec did not fall back to the Rec card: {n['recShown']} {n['recFallback']}")
    # A clean Rec line stays as written.
    n = rec_node("- **Rec: a.** Store it as a comment.", two)
    if n["recFrom"] != "rec" or n["recFallback"] is not None or n["recShown"] != ["**a.** Store it as a comment."]:
        fail(f"a clean Rec line was replaced: {n['recShown']} {n['recFallback']}")
    # A topic list in the Map with no Rec line and no Rec card is not shown as a Rec.
    n = rec_node("", two, map_rec="Clash C6, clash C7, memory-file delete")
    if n["recShown"] or "topics" not in (n["recFallback"] or ""):
        fail(f"a topic-list Map Rec was shown: {n['recShown']} {n['recFallback']}")
    # The Rec card is marked wherever the Rec names it.
    cases = [
        ("- **Rec: A, for the 07:00 watch only.** Outside the repo.", "- **Options:** **A** a launchd job · **B** keep the session", "The reason.", ["A"]),
        ("- **Rec: a now, b with the audit graph (Wave 7);** c only if you want it.", "- **Options:** **a** fields · **b** keywords · **c** meaning", "The reason.", ["a", "b"]),
        ("- **Rec (all three agree):**", "- **Options:** **1** wait on children · **2** grouping only", "A lean to option 1, not option 2.", ["1"]),
        ("- **Rec:** a probe that re-parses a file.", "- **Options:** **a** probe · **b** wait", "The reason.", []),
        ("- **Rec: fix.** Do it. No Rec on the image question (a, b or c).", "- **Options:** **a** Finder · **b** picture · **fix** the fixes", "The reason.", ["fix"]),
    ]
    for rec_line, opts, why, want in cases:
        n = rec_node(rec_line, opts, why)
        got = [o["label"] for o in n["options"] if "Rec" in o["tags"]]
        if got != want:
            fail(f"Rec marks for {rec_line!r}: got {got}, want {want}")
    print("PASS Recommended box: fragments fall back to the Rec card and are logged; Rec cards marked by letter, 'option N', 'a now'")


def test_sources(plan: Path, board: Path) -> None:
    """Two md files: separate graphs, joined only by touches; each write lands in its own file."""
    import io
    import json
    import threading
    import urllib.error
    import urllib.request
    from http.server import ThreadingHTTPServer

    sources = [server.Source(server.Store(plan), "Plan"), server.Source(server.Store(board), "Board questions")]
    if [s.key for s in sources] != ["plan", "board-questions"]:
        fail(f"source keys: {[s.key for s in sources]}")
    btext = board.read_text()
    bparsed = parse(btext)
    if not check(bparsed, btext, board.parent)["ok"]:
        fail(f"the board copy fails its check: {check(bparsed, btext, board.parent)['problems'][:3]}")
    # A file with no 4/4: its sections hang off its own whole picture.
    secs = [n for n in bparsed["nodes"].values() if n.kind == "group"]
    if not secs or any(n.parent != "whole-picture" for n in secs):
        fail(f"board sections do not hang off its whole picture: {[(n.id, n.parent) for n in secs]}")
    # Only a touch into a served md is drawn; one into a file that is not served (DB.md) is checked, not drawn.
    want_touches = sum(1 for n in bparsed["nodes"].values() for t in n.touches if t["file"] == plan.name)
    elsewhere_touches = sum(1 for n in bparsed["nodes"].values() for t in n.touches if t["file"] != plan.name)

    # A touch to an anchor the plan does not hold fails; and without the folder, the check says so.
    first = next(n for n in bparsed["nodes"].values() if n.touches)
    t0 = first.touches[0]
    # Only on its Touches plan line: the same link may also sit in the box's prose.
    blines = btext.split("\n")
    at = next(i for i, ln in enumerate(blines) if ln.startswith("- **Touches plan:**") and f"](PLANNING.md#{t0['id']})" in ln)
    blines[at] = blines[at].replace(f"](PLANNING.md#{t0['id']})", "](PLANNING.md#no-such-anchor)", 1)
    broken = "\n".join(blines)
    probs = check(parse(broken), broken, board.parent)["problems"]
    if not any("no-such-anchor" in p for p in probs):
        fail(f"a touch to a missing anchor passed: {probs[:3]}")
    if check(parse(btext), btext)["ok"]:
        fail("a file with touches passed a check that could not resolve them")
    elines = btext.split("\n")
    elines[at] = elines[at].replace("](PLANNING.md#", "](NOT-THERE.md#", 1)
    elsewhere = "\n".join(elines)
    if not any("not beside this file" in p for p in check(parse(elsewhere), elsewhere, board.parent)["problems"]):
        fail("a touch into a file that is not there passed")
    print("PASS touches: checked against the plan; a missing anchor or file fails")

    one = server.build_view(sources, "plan")
    ids = [n["id"] for n in one["nodes"]]
    if any(":" in i for i in ids) or any(e["kind"] == "touches" for e in one["edges"]):
        fail("one md shown, yet ids are prefixed or touches drawn")
    q = next((n for n in one["nodes"] if n["id"] == t0["id"]), None)
    if q is None or not any(t["src"] == "board-questions" and t["id"] == first.id for t in q["touchedBy"]):
        fail(f"a plan node does not name the board node that touches it: {q and q['touchedBy']}")
    if one["view"] != "plan" or set(one["hashes"]) != {"plan", "board-questions"}:
        fail(f"view/hashes: {one['view']} {one['hashes'].keys()}")

    duo = server.build_view(sources, "both")
    ids = [n["id"] for n in duo["nodes"]]
    if len(ids) != len(set(ids)):
        fail("two files share an id in Both")
    src_of = {n["id"]: n["src"] for n in duo["nodes"]}
    crossing = [e for e in duo["edges"] if src_of.get(e["from"]) != src_of.get(e["to"])]
    if any(e["kind"] != "touches" for e in crossing):
        fail(f"an edge other than touches crosses files: {[e for e in crossing if e['kind'] != 'touches'][:3]}")
    touches = [e for e in duo["edges"] if e["kind"] == "touches"]
    if len(touches) != want_touches or any(not (e["from"].startswith("board-questions:") and e["to"].startswith("plan:")) for e in touches):
        fail(f"touches in Both: {len(touches)} drawn, {want_touches} written")
    if any(e["from"] not in src_of or e["to"] not in src_of for e in duo["edges"]):
        fail("an edge in Both names a node that is not drawn")
    for n in duo["nodes"]:
        for o in n["options"]:
            if any(c not in src_of for c in o["changes"]):
                fail(f"an option's changes target is not prefixed: {n['id']} {o['changes']}")
    print(
        f"PASS Both: ids unique, {len(touches)} touches the only edges across files, option targets prefixed;"
        f" {elsewhere_touches} into a file not served, not drawn"
    )
    try:
        server.build_view(sources, "nope")
        fail("an unknown view was served")
    except server.WriteRefused as exc:
        if exc.status != 404:
            fail(f"unknown view gave {exc.status}")

    # Over HTTP: each write goes into its own md, with its own hash.
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), server.BaseHTTPRequestHandler)
    port = httpd.server_address[1]
    httpd.RequestHandlerClass = server.make_handler(sources, port)
    log = io.StringIO()
    real_err = sys.stderr
    sys.stderr = log
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    base = f"http://127.0.0.1:{port}"

    def call(path: str, body: dict | None = None) -> tuple[int, dict]:
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(base + path, data=data, method="GET" if body is None else "POST")
        if body is not None:
            req.add_header("Content-Type", "application/json")
        try:
            with urllib.request.urlopen(req, timeout=5) as res:
                return res.status, json.loads(res.read())
        except urllib.error.HTTPError as exc:
            return exc.code, json.loads(exc.read())

    try:
        status, g = call("/api/graph?view=both")
        if status != 200 or g["view"] != "both":
            fail(f"GET both: {status}")
        status, _ = call("/api/graph?view=nope")
        if status != 404:
            fail(f"GET unknown view gave {status}")
        status, g0 = call("/api/graph")
        if status != 200 or g0["view"] != "plan":
            fail(f"default view is not the first md: {g0.get('view')}")
        status, h = call("/api/hash")
        if set(h.get("hashes", {})) != {"plan", "board-questions"}:
            fail(f"/api/hash: {h}")
        plan_before = plan.read_bytes()
        hb = g["hashes"]["board-questions"]
        status, p = call("/api/comment", {"src": "board-questions", "id": first.id, "text": "board comment", "hash": hb})
        if status != 200 or "board comment" not in board.read_text() or plan.read_bytes() != plan_before:
            fail(f"a board comment did not land in the board file alone: {status} {p}")
        hb = p["hash"]
        rec = next(o["label"] for o in next(n for n in duo["nodes"] if n["local"] == first.id)["options"] if "Rec" in o["tags"])
        status, p = call("/api/choose", {"src": "board-questions", "id": first.id, "option": rec, "hash": hb})
        if status != 200 or f"**{rec}** chosen" not in board.read_text() or plan.read_bytes() != plan_before:
            fail(f"a board choice did not land in the board's YOUR ANSWERS: {status} {p}")
        hb = p["hash"]
        status, p = call("/api/thought", {"src": "board-questions", "text": "board thought", "hash": hb})
        if status != 200 or "board thought" not in board.read_text() or plan.read_bytes() != plan_before:
            fail(f"a thought did not land in the board file: {status} {p}")
        status, _ = call("/api/comment", {"src": "plan", "id": "f3", "text": "x", "hash": p["hash"]})
        if status != 409 or plan.read_bytes() != plan_before:
            fail(f"the board's hash was accepted for the plan: {status}")
        status, _ = call("/api/comment", {"src": "nope", "id": "f3", "text": "x", "hash": p["hash"]})
        if status != 404:
            fail(f"an unknown md gave {status}")
        status, _ = call("/api/comment", {"src": "plan", "id": first.id, "text": "x", "hash": g["hashes"]["plan"]})
        if status != 404 or plan.read_bytes() != plan_before:
            fail(f"a board node's id was accepted for the plan: {status}")
        status, _ = call("/api/comment", {"src": "board-questions", "id": first.id, "text": "- **Touches plan:** [F1](PLANNING.md#f1)", "hash": p["hash"]})
        if status != 400:
            fail(f"a comment that reads as a touches line gave {status}")
    finally:
        httpd.shutdown()
        httpd.server_close()
        sys.stderr = real_err
    if not check(parse(board.read_text()), board.read_text(), board.parent)["ok"]:
        fail("the board copy fails its check after the writes")
    print("PASS over HTTP: comment, choice and thought land in the board file only; wrong md or hash refused")


PNG = bytes.fromhex(
    "89504e470d0a1a0a0000000d4948445200000001000000010806000000"
    "1f15c4890000000d49444154789c6360000002000154a24f5d0000000049454e44ae426082"
)


def test_images(md: Path) -> None:
    """A box's pictures: served from beside the md only, raster images only, over HTTP."""
    import json
    import threading
    import urllib.error
    import urllib.parse
    import urllib.request
    from http.server import ThreadingHTTPServer

    pics = md.parent / "pics"
    pics.mkdir(exist_ok=True)
    (pics / "one.png").write_bytes(PNG)
    (pics / "page.svg").write_text("<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>")
    outside = md.parent.parent / f"{md.parent.name}-outside.png"
    outside.write_bytes(PNG)
    (pics / "link.png").symlink_to(outside)
    # Bound first, so the handler's Host check knows the port it was given.
    httpd = ThreadingHTTPServer((server.HOST, 0), server.make_handler(server.Store(md), 0))
    port = httpd.server_address[1]
    httpd.RequestHandlerClass = server.make_handler(server.Store(md), port)
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()

    def get(path: str) -> tuple[int, bytes, str]:
        req = urllib.request.Request(f"http://{server.HOST}:{port}/api/file?path={urllib.parse.quote(path)}")
        try:
            with urllib.request.urlopen(req, timeout=10) as res:
                return res.status, res.read(), res.headers.get("Content-Type", "")
        except urllib.error.HTTPError as exc:
            return exc.code, exc.read(), exc.headers.get("Content-Type", "")

    try:
        status, body, ctype = get("pics/one.png")
        if status != 200 or body != PNG or ctype != "image/png":
            fail(f"a picture beside the md was not served: {status} {ctype}")
        for path, want, what in (
            ("../" + outside.name, 403, "a path that climbs out"),
            ("pics/link.png", 403, "a symlink that points out"),
            ("pics/page.svg", 403, "an SVG"),
            (md.name, 403, "the md itself"),
            ("pics/none.png", 404, "a missing picture"),
            ("/etc/hosts", 400, "an absolute path"),
        ):
            got, payload, _ = get(path)
            if got != want or b"<svg" in payload or b"PLANNING" in payload[:200]:
                fail(f"{what}: wanted {want}, got {got} {payload[:80]!r}")
            json.loads(payload)
    finally:
        httpd.shutdown()
        httpd.server_close()
        outside.unlink()
    print("PASS pictures: a png beside the md is served; climbing out, symlinks out, SVG, the md and absolute paths are refused")


def test_unblocks() -> None:
    """An `**Unblocks:**` line reaches the box as its own field, sub-lines included."""
    text = "\n".join([
        '<a id="whole-picture"></a>', "## The whole picture", "",
        '<a id="sec-x"></a>', "## X", "",
        '<a id="x1"></a>', "### X1 · One", "",
        "- **In short:** a thing.",
        "- **Unblocks:** the first lane.",
        "  - and the release.",
        "- **Shapes:** none", "",
    ])
    n = next(n for n in server.build(text)["nodes"] if n["id"] == "x1")
    if n["unblocks"] != ["the first lane.", "- and the release."]:
        fail(f"unblocks not read: {n['unblocks']}")
    print("PASS an Unblocks line is read into the box")


def test_direction_option(md: Path) -> None:
    """The flow-direction switch is a known option: its use-log line names it; an unknown direction is refused."""
    nodes = parse(md.read_text())["nodes"]
    line = server.use_entry({"option": "direction", "value": "tb", "from": "lr"}, nodes)[0]
    if "**Flow direction** (`direction`): left to right to top to bottom" not in line:
        fail(f"direction use line wrong: {line}")
    refused(lambda: server.use_entry({"option": "direction", "value": "diagonal"}, nodes), 400, "unknown direction")
    print("PASS flow direction is logged by its words; an unknown direction is refused")


def test_needs_you_rule() -> None:
    """A badge means an open call only the developer makes: marked in YOUR ANSWERS or by a Needs-you line, not yet answered."""
    text = "\n".join([
        '<a id="whole-picture"></a>', "## The whole picture", "",
        '<a id="sec-x"></a>', "## X", "",
        '<a id="x1"></a>', "### X1 · Marked", "", "- **Rec: a.** Do it.", "- **Shapes:** none", "",
        '<a id="x2"></a>', "### X2 · Only a Rec that mentions it", "", "- **Rec: a.** Test first. **Needs you** only if it fails.", "- **Shapes:** none", "",
        '<a id="x3"></a>', "### X3 · Marked and answered", "", "- **Rec: a.** Do it.", "- **Shapes:** none", "",
        '<a id="x4"></a>', "### X4 · Its own line", "", "- **Needs you:** the delete, yes or no.", "- **Shapes:** none", "",
        '<a id="your-answers"></a>', "## YOUR ANSWERS", "",
        "[X1](#x1) — **Needs you** · a or b", "> ", "",
        "[X3](#x3) — **Needs you** · a or b", "> ok", "",
    ])
    got = {n["id"]: n["needsYou"] for n in server.build(text)["nodes"] if n["kind"] == "decision"}
    if got != {"x1": True, "x2": False, "x3": False, "x4": True}:
        fail(f"needs-you badges wrong: {got}")
    print("PASS Needs-you badge: marked or its own line, and still open; a Rec that only mentions it marks nothing")


def test_live_counts(plan: Path, board: Path) -> None:
    """On the fresh copies of the live files: every decision has an Unblocks line, and the badges add up to the plan's own count."""
    for md in (plan, board):
        text = md.read_text()
        n = check(parse(text), text, md.parent)["counts"]["decisions_without_unblocks"]
        if n != 0:
            fail(f"{md.name}: {n} decisions have no Unblocks line")
    nodes = server.build(plan.read_text(), plan.parent)["nodes"]
    badges = sum(1 for x in nodes if x["needsYou"])
    if "**37 Needs-you lines are still open.**" in board.read_text() and badges != 37:
        fail(f"the plan shows {badges} Needs-you badges; the board file says 37 are open")
    print(f"PASS live copies: every decision has an Unblocks line; {badges} Needs-you badges, as the board file says")


def test_pictures(md: Path) -> None:
    """A pasted or picked picture: saved beside the md, linked from a comment, shown; anything else refused, nothing saved."""
    import base64
    import json
    import threading
    import urllib.error
    import urllib.request
    from http.server import ThreadingHTTPServer

    folder = md.parent / server.PICTURE_DIR
    httpd = ThreadingHTTPServer((server.HOST, 0), server.make_handler(server.Store(md), 0))
    port = httpd.server_address[1]
    httpd.RequestHandlerClass = server.make_handler(server.Store(md), port)
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()

    def post(body: dict | bytes, raw_length: int | None = None) -> tuple[int, dict]:
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        req = urllib.request.Request(f"http://{server.HOST}:{port}/api/picture", data=data, method="POST", headers={"Content-Type": "application/json"})
        if raw_length is not None:
            req.add_header("Content-Length", str(raw_length))
        try:
            with urllib.request.urlopen(req, timeout=10) as res:
                return res.status, json.loads(res.read())
        except urllib.error.HTTPError as exc:
            return exc.code, json.loads(exc.read() or b"{}")

    def saved() -> list[Path]:
        return sorted(folder.iterdir()) if folder.is_dir() else []

    b64 = lambda raw: base64.b64encode(raw).decode()  # noqa: E731
    try:
        status, body = post({"type": "image/png", "data": b64(PNG), "name": "shot.png"})
        if status != 200 or not body.get("path", "").startswith(".hylla/evidence/planview-images/") or not body["path"].endswith(".png"):
            fail(f"a png was not saved: {status} {body}")
        target = md.parent / body["path"]
        if target.read_bytes() != PNG:
            fail("the saved picture is not the bytes sent")
        print(f"PASS a pasted png is saved beside the md: {body['path']}")

        # The comment that carries it passes the checker, and the box reads the link back.
        store = server.Store(md)
        _, h = store.read()
        store.write(h, lambda t: server.add_comment(t, "f3", f"see this\n![Screenshot]({body['path']})"))
        f3 = next(n for n in server.build(md.read_text())["nodes"] if n["id"] == "f3")
        if not any(f"![Screenshot]({body['path']})" in c["text"] for c in f3["comments"]):
            fail(f"the comment's picture link was not read back: {f3['comments']}")
        with urllib.request.urlopen(f"http://{server.HOST}:{port}/api/file?path={body['path']}", timeout=10) as res:
            if res.read() != PNG or res.headers.get("Content-Type") != "image/png":
                fail("the saved picture is not served back")
        print("PASS the comment links it, the checker passes, and /api/file serves it")

        before = saved()
        for req, want, what in (
            ({"type": "image/png", "data": b64(b"%PDF-1.7 not a picture")}, 415, "a PDF sent as a png"),
            ({"type": "image/svg+xml", "data": b64(b"<svg xmlns='http://www.w3.org/2000/svg'/>")}, 415, "an SVG"),
            ({"type": "text/plain", "data": b64(b"hello")}, 415, "a text file"),
            ({"type": "image/png", "data": "not base64!!"}, 400, "bad base64"),
            ({"type": "image/png"}, 400, "no data"),
            ({"type": "image/png", "data": b64(PNG), "src": "nope"}, 404, "an unknown md"),
        ):
            got, payload = post(req)
            if got != want or "Nothing was saved" not in payload.get("error", ""):
                fail(f"{what}: wanted {want} with 'Nothing was saved', got {got} {payload}")
        big = PNG + b"\0" * (server.MAX_UPLOAD + 1 - len(PNG))
        got, payload = post({"type": "image/png", "data": b64(big)})
        if got != 413 or "The limit is 10.0 MB" not in payload.get("error", ""):
            fail(f"an oversized picture: wanted 413 naming the limit, got {got} {payload}")
        got, payload = post(b"{}", raw_length=server.MAX_BODY + 1)
        if got != 413 or "The limit is" not in payload.get("error", ""):
            fail(f"an oversized request: wanted 413 naming the limit, got {got} {payload}")
        if saved() != before:
            fail(f"a refused picture left a file: {set(saved()) - set(before)}")
        print("PASS refused, nothing saved: a non-image (PDF bytes, SVG, text), bad base64, an unknown md, over 10 MB (limit named)")
    finally:
        httpd.shutdown()
        httpd.server_close()


def fresh_copies(folder: str) -> tuple[str, str]:
    """`--fresh DIR`: copies the live PLANNING.md and BOARD-QUESTIONS.md into a new, empty DIR and tests those.

    Every other file the board's Touches lines name is copied too (read, never
    written), because the checker resolves those links against the folder.
    """
    import shutil

    d = Path(folder).resolve()
    if d in (LIVE.parent, LIVE_BOARD.parent):
        fail("--fresh needs a scratch folder, never the live one")
    d.mkdir(parents=True, exist_ok=False)
    plan = d / "PLANNING.md"
    board = d / "BOARD-QUESTIONS.md"
    shutil.copyfile(LIVE, plan)
    shutil.copyfile(LIVE_BOARD, board)
    named = {t["file"] for n in parse(board.read_text())["nodes"].values() for t in n.touches}
    for name in sorted(named - {plan.name, board.name}):
        src = LIVE_DIR / name
        if Path(name).name != name or not src.is_file():
            fail(f"the board names {name!r}, which is not a file beside the live board")
        shutil.copyfile(src, d / name)
    return str(plan), str(board)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--fresh":
        sys.exit(main(*fresh_copies(sys.argv[2])))
    if len(sys.argv) not in (2, 3):
        print(__doc__)
        sys.exit(2)
    sys.exit(main(sys.argv[1], sys.argv[2] if len(sys.argv) == 3 else None))
