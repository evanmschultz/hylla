"""Write-path tests for server.py. Standard library only.

Run:  python3 -B test_server.py <a COPY of PLANNING.md>
Every write goes to that copy. Never point it at the live file.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import server  # noqa: E402
from edges import check, parse  # noqa: E402

LIVE = Path("/Users/evanschultz/Developer/hylla/hylla/main/PLANNING.md").resolve()


def fail(msg: str) -> None:
    print("FAIL:", msg)
    sys.exit(1)


def main(path: str) -> int:
    md = Path(path).resolve()
    if md == LIVE:
        fail("refusing to write test text into the live PLANNING.md")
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
    h2 = store.write(h1, lambda t: server.add_comment(t, "f8", "last in section"))
    lines = md.read_text().split("\n")
    j = lines.index('<a id="sec-p"></a>')
    if "last in section" not in "\n".join(lines[j - 6 : j]) or "---" not in lines[j - 2]:
        fail(f"comment on F8 misplaced: {lines[j-6:j]}")
    print("PASS comment on F8 sits above the section rule")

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
    nodes = parse(md.read_text())["nodes"]
    _, h = store.read()

    # A use-log line: section made once, at the end; later lines append in order.
    e1 = server.use_entry({"option": "depth", "value": "2", "from": "all", "focus": "p1"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.USE_HEADING, server.USE_INTRO, e1))
    e2 = server.use_entry({"option": "collapse", "value": "on", "item": "sec-f"}, nodes)
    h = store.write(h, lambda t: server.append_to_section(t, server.USE_HEADING, server.USE_INTRO, e2))
    t = md.read_text()
    use = section(t, server.USE_HEADING)
    if t.count(server.USE_HEADING) != 1:
        fail("use section made more than once")
    lines = [ln for ln in use if ln.startswith("- ")]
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


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print(__doc__)
        sys.exit(2)
    sys.exit(main(sys.argv[1]))
