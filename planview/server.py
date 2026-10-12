"""Plan view server: the md files are the database. Python standard library only.

Reads every md on every request (no cache), so an edit on disk shows on reload.
Writes append to the md the node belongs to: a comment under a node, an
option choice in YOUR ANSWERS, and, each in its own section at the end, a
general thought, a use-log line for an option switched, and a "This should be
in Hylla" line. A screenshot pasted into a thought or a comment is saved
beside the md, under .hylla/evidence/planview-images/, and the text links it. Every write is refused when that file changed since the page
read it, and refused when it would make the checker in edges.py fail where it
passed.

Several `--md` files are served as SEPARATE graphs. The page shows one, or
"Both": the graphs side by side, joined only by their `**Touches plan:**`
links. `--md Label=PATH` names a file on the page; a bare PATH is named after
its file.

Run:  python3 -B server.py --md <PLANNING.md> [--md <another md>] [--port 8765]
                          [--lan | --tailnet | --bind ADDR ...] [--graph-dist DIR]
It listens on 127.0.0.1 only. With --lan it also listens on the Mac's LAN
address, prints the URLs with a random token on one line, and refuses (403)
every request, on either address, that does not carry that token. The page
opened on this Mac shows the phone link; a request over the LAN never gets it.

With --tailnet (the Mac's Tailscale address) or --bind ADDR it also listens on
that address, which must be in 100.64.0.0/10: never 0.0.0.0, never a Wi-Fi or
LAN address. Every request over that address needs the token, exactly as with
--lan; a request from 127.0.0.1 needs none, so the Mac's own browser opens the
plain URL. --graph-dist serves the graph prototype's build under /graph/,
behind the same token.

With --behind-tailscale-serve it listens on 127.0.0.1 only, and `tailscale
serve` forwards the tailnet's HTTPS to it. Forwarded requests arrive FROM
127.0.0.1, so in this mode every request needs the token, the Mac's own
included, and the Host check also accepts this Mac's MagicDNS name. In every
mode, a request carrying a forwarding header (Tailscale's identity headers,
X-Forwarded-*, Forwarded) is treated as remote: it needs the token and never
gets the phone link.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import datetime as dt
import hashlib
import hmac
import http.cookies
import ipaddress
import json
import mimetypes
import os
import re
import secrets
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import urllib.parse
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from edges import (  # noqa: E402
    BRIEF_WHY,
    EXPLAIN,
    HEADER_OPTION,
    LINK,
    brief,
    check,
    is_topic_list,
    parse,
    rec_head,
    rec_problem,
)

HOST = "127.0.0.1"
WEB_DIST = HERE / "web" / "dist"
TMP_DIR = HERE / ".tmp"
AUTHOR = "Evan"
MAX_TEXT = 20000

FIELD = re.compile(r"^- \*\*(.+?)\*\*\s*(.*)$")
CHOSEN = re.compile(r"^\*\*([^*]+)\*\* chosen\b")
COMMENT = re.compile(r"^> \*\*(.+?), (\d{4}-\d{2}-\d{2} \d{2}:\d{2}):\*\*\s?(.*)$")
ANSWER_ENTRY = re.compile(r"^\[([^\]]+)\]\(#([^)\s]+)\)\s*—\s*(.*)$")
ANCHOR_LINE = re.compile(r'^<a id="([^"]+)"></a>\s*$')
LINE_PREFIX = re.compile(r"^line \d+: ")
THOUGHTS_HEADING = "## General thoughts"
THOUGHTS_INTRO = "Written from the plan view's bottom bar, newest last."
USE_HEADING = "## Prototype use"
USE_INTRO = "Written by the plan view: each option switched, and when, newest last. It shows which options mattered."
BUILD_HEADING = "## Build into Hylla"
BUILD_INTRO = "Written by the plan view's \"This should be in Hylla\" buttons, newest last."
TOKEN_COOKIE = "planview_token"
# Tailscale hands out IPv4 addresses from the shared CGNAT block only, so an
# address outside it is not reachable over the tailnet and binding it would
# expose the server somewhere else.
TAILNET = ipaddress.ip_network("100.64.0.0/10")
# The graph prototype's build, served under one path on this server.
GRAPH_PREFIX = "/graph/"
GRAPH_PAGE = "graphproto.html"
# Headers a proxy adds. `tailscale serve` (ipn/ipnlocal/serve.go) always sets
# X-Forwarded-Host and X-Forwarded-For, plus Tailscale-User-* for a signed-in
# peer; the rest come from other proxies. Any one of them means the request
# came from elsewhere, even though the socket says 127.0.0.1.
FORWARD_HEADERS = (
    "Forwarded",
    "X-Forwarded-For",
    "X-Forwarded-Host",
    "X-Forwarded-Proto",
    "X-Real-IP",
    "Tailscale-User-Login",
    "Tailscale-User-Name",
    "Tailscale-User-Profile-Pic",
    "Tailscale-Headers-Info",
    "Tailscale-Funnel-Request",
    "Tailscale-App-Capabilities",
)
MAGICDNS = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*\.ts\.net$")

ON_OFF = {"on": "on", "off": "off"}
# Every option the page's options panel offers: key -> (name, {value: words}).
# The server writes only these words, so a use-log line holds no free text.
OPTIONS: dict[str, tuple[str, dict[str, str]]] = {
    "layout": ("Layout", {"flow": "Flow", "graph": "Knowledge graph"}),
    "direction": ("Flow direction", {"lr": "left to right", "tb": "top to bottom"}),
    "depth": ("Highlight depth", {"1": "1 step", "2": "2 steps", "all": "whole chain"}),
    # No values: named only by "This should be in Hylla", never switched itself.
    "chain": ("Which edge kinds the chain counts", {}),
    "chain-contains": ("Chain counts contains", ON_OFF),
    "chain-shapes": ("Chain counts shapes", ON_OFF),
    "chain-changes": ("Chain counts changes", ON_OFF),
    "chain-blocked_by": ("Chain counts blocked-by", ON_OFF),
    "group": ("Group by section", ON_OFF),
    "collapse": ("Collapse a section", ON_OFF),
    "labels": ("Label density", {"all": "all names", "chain": "focus and chain only"}),
    "show": ("Show", {"all": "all", "unanswered": "unanswered only", "answered": "answered only"}),
}
# Options that name the section or item they act on.
OPTION_NEEDS_ITEM = {"collapse"}


class WriteRefused(Exception):
    def __init__(self, status: int, message: str, problems: list[str] | None = None):
        super().__init__(message)
        self.status = status
        self.message = message
        self.problems = problems or []


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def now() -> str:
    return dt.datetime.now().strftime("%Y-%m-%d %H:%M")


# ---------------------------------------------------------------- reading


def field_blocks(body: list[str]) -> list[dict]:
    """Top-level `- **Label** rest` bullets, each with its indented continuation lines."""
    blocks: list[dict] = []
    cur: dict | None = None
    for raw in body:
        m = FIELD.match(raw)
        if m:
            cur = {"label": m.group(1).strip(), "rest": m.group(2).strip(), "sub": []}
            blocks.append(cur)
            continue
        if raw.strip() == "":
            continue
        if cur is not None and raw.startswith("  "):
            cur["sub"].append(raw[2:])
            continue
        cur = None
    return blocks


def kind_of(label: str) -> str:
    low = label.lower().rstrip(":").strip()
    if low == "q":
        return "question"
    if low.startswith("rec"):
        return "rec"
    if low.startswith("options"):
        return "options"
    if low.startswith("needs you"):
        return "needs"
    return "other"


def with_changes(opts: list[dict], changes: list[dict]) -> list[dict]:
    """Each option's `→ changes` targets; a changes line naming no known option becomes its own card."""
    for o in opts:
        o["changes"] = []
    for ch in changes:
        target = next((o for o in opts if o["label"] == ch["option"]), None)
        if target is None:
            opts.append({
                "label": ch["option"], "text": "", "short": "", "changes": list(ch["targets"]), "numbered": False,
                "means": None, "costs": None, "opens": None, "tags": [],
            })
        else:
            target["changes"].extend(t for t in ch["targets"] if t not in target["changes"])
    return opts


def tag_answers(opts: list[dict], answer: list[str]) -> None:
    """Marks the option the developer chose in YOUR ANSWERS; "ok" marks the Rec."""
    for line in answer:
        m = CHOSEN.match(line)
        if m:
            picked = [o for o in opts if o["label"] == m.group(1).strip()]
        elif line.startswith("ok"):
            picked = [o for o in opts if "Rec" in o["tags"]]
        else:
            picked = []
        for o in picked:
            if "Your answer" not in o["tags"]:
                o["tags"].append("Your answer")


def rec_lines(block: dict) -> list[str]:
    label = block["label"].rstrip(":").strip()
    head = label[3:].lstrip(" :,;").strip() if label.lower().startswith("rec") else label
    rest = block["rest"]
    gap = "" if rest[:1] in (",", ".", ";", ":", "") else " "
    first = (f"**{head}**{gap}" if head else "") + rest
    lines = [first.strip()] if first.strip() else []
    lines.extend(rec_sub(block))
    return lines


def rec_sub(block: dict) -> list[str]:
    """The Rec's own sub-lines. The Why and each option's Means, Costs and Opens
    or blocks are sent on their own (`why`, `options`), so the box shows each once."""
    return [
        ln for ln in block["sub"]
        if not BRIEF_WHY.match(ln) and not EXPLAIN.match(ln) and not HEADER_OPTION.match(ln)
    ]


def card_line(o: dict) -> str:
    words = (o["text"] or o["means"] or "").strip()
    if words and words[-1] not in ".!?":
        words += "."
    if o["label"].lower() == words.rstrip(".!?").lower():
        # The card is named by its own words: say them once.
        return f"**{words}**"
    return f"**{o['label']}.** {words}".strip()


def rec_box(
    rec: dict | None, options: list[dict], map_rec: str | None
) -> tuple[list[str], list[str], str | None, str | None]:
    """The Recommended box's lines, where they came from, and why it fell back.

    The box must read alone (DL-471): a Rec line that cannot is replaced by the
    Rec card's letter and words, and the Why still follows. Returns
    (first lines, lines after the Why, source, fallback reason); source is
    "rec", "card", "map" or None.
    """
    cards = [card_line(o) for o in options if "Rec" in o["tags"]]
    if rec is not None:
        whole = rec_lines(rec)
        sub = rec_sub(rec)
        after = whole[1:]
        problem = rec_problem(rec_head(rec["label"]), rec["rest"])
        if problem is None:
            return whole[:1], after, "rec", None
        # With no words on the Rec line, its first sub-line stood in as the line: keep it.
        kept = sub if len(whole) == len(sub) else after
        if cards:
            return cards, kept, "card", problem
        if problem == "the Rec line only names the option":
            # A bare "YES." names no card, but it is a whole answer.
            return whole[:1], after, "rec", None
        return [], kept, None, problem + "; no option is marked Rec"
    if cards:
        return cards, [], "card", "no Rec line; the Rec option stands in"
    if map_rec:
        if is_topic_list(map_rec):
            return [], [], None, "the Map's Rec is a list of topics; no option is marked Rec"
        return [map_rec], [], "map", None
    return [], [], None, None


def parse_map(lines: list[str]) -> dict[str, dict]:
    rows: dict[str, dict] = {}
    in_map = False
    for raw in lines:
        if raw.strip() == '<a id="map"></a>':
            in_map = True
            continue
        if in_map and raw.strip() == "---":
            break
        if in_map and raw.startswith("| ["):
            cells = [c.strip() for c in raw.strip().strip("|").split("|")]
            ids = LINK.findall(cells[0])
            if ids and len(cells) >= 3:
                rows[ids[0][1]] = {"question": cells[1], "rec": cells[2]}
    return rows


def parse_answers(lines: list[str]) -> dict[str, dict]:
    """Each YOUR ANSWERS entry: the prompt line and the `>` lines under it."""
    out: dict[str, dict] = {}
    try:
        start = lines.index('<a id="your-answers"></a>')
    except ValueError:
        return out
    i = start + 1
    while i < len(lines):
        raw = lines[i]
        if raw.startswith("## ") and i > start + 2:
            break
        m = ANSWER_ENTRY.match(raw)
        if m:
            nid = m.group(2)
            j = i + 1
            answer: list[str] = []
            while j < len(lines) and lines[j].startswith(">"):
                answer.append(lines[j][1:].strip())
                j += 1
            out[nid] = {"prompt": m.group(3), "line": i + 1, "answer": [a for a in answer if a]}
            i = j
            continue
        i += 1
    return out


def comments_in(body: list[str]) -> list[dict]:
    out: list[dict] = []
    cur: dict | None = None
    for raw in body:
        m = COMMENT.match(raw)
        if m:
            cur = {"author": m.group(1), "time": m.group(2), "text": m.group(3)}
            out.append(cur)
            continue
        if cur is not None and raw.startswith(">"):
            cur["text"] += "\n" + raw[1:].strip()
            continue
        cur = None
    return out


def build(text: str, base: Path | None = None) -> dict:
    """One md as the page draws it. `base`, the md's folder, resolves its Touches plan links."""
    parsed = parse(text)
    result = check(parsed, text, base)
    lines = text.splitlines()
    map_rows = parse_map(lines)
    answers = parse_answers(lines)
    nodes_out = []
    edges_out = []
    fallbacks: list[dict] = []
    for nid in parsed["order"]:
        n = parsed["nodes"][nid]
        body = n.body
        while body and body[-1].strip() in ("", "---"):
            body = body[:-1]
        blocks = field_blocks(body)
        question = next((b for b in blocks if kind_of(b["label"]) == "question"), None)
        rec = next((b for b in blocks if kind_of(b["label"]) == "rec"), None)
        context = n.kind == "context"
        plain = brief(body, context=context)
        # A read-first page is never a choice (DL-471): no option cards.
        options = [] if context else with_changes(plain["options"], n.changes)
        answer = answers.get(nid, {}).get("answer", [])
        tag_answers(options, answer)
        row = map_rows.get(nid, {})
        short = row.get("rec")
        if short is None and n.kind in ("group", "context"):
            short = next((ln.strip() for ln in body if ln.strip() and not ln.startswith(("#", "<", "-", "|", "`", "**Shapes"))), None)
        title = n.title
        ident = title.split(" · ", 1)[0] if " · " in title and n.kind == "decision" else None
        if n.kind == "decision":
            rec_shown, rec_more, rec_from, rec_fallback = rec_box(rec, options, row.get("rec"))
        elif rec is not None and not context:
            rec_shown, rec_more, rec_from, rec_fallback = rec_lines(rec)[:1], rec_lines(rec)[1:], "rec", None
        else:
            rec_shown, rec_more, rec_from, rec_fallback = [], [], None, None
        if rec_fallback is not None:
            fallbacks.append({"id": nid, "ident": ident, "reason": rec_fallback, "from": rec_from})
        unblocks = next((b for b in blocks if b["label"].rstrip(":").strip().lower() == "unblocks"), None)
        nodes_out.append({
            "id": nid,
            "kind": n.kind,
            # What answering this opens, in the file's own words: the chain's header and the box say it.
            "unblocks": ([unblocks["rest"]] if unblocks["rest"] else []) + unblocks["sub"] if unblocks else [],
            "ident": ident,
            "title": title,
            "line": n.line,
            "parent": n.parent,
            "question": question["rest"] if question else row.get("question"),
            "questionFromMap": question is None and "question" in row,
            "options": options,
            "optionsLeftOut": plain["optionsLeftOut"],
            "rec": rec_lines(rec) if rec and not context else [],
            # The box's first Rec lines, which always read alone (DL-471).
            "recShown": rec_shown,
            "recMore": rec_more,
            "recFrom": rec_from,
            "recFallback": rec_fallback,
            "inShort": plain["inShort"],
            "words": plain["words"],
            "why": plain["why"],
            "answerSoFar": plain["answerSoFar"],
            "missing": plain["missing"],
            "items": plain["items"],
            "short": short,
            # Open calls only you can make: marked so in YOUR ANSWERS or by a `- **Needs you:**` line, and not
            # answered yet. A Rec that says "Needs you only if it fails" marks nothing, so the badges add up to
            # the file's own open count.
            "needsYou": not context and not answer and (
                any(kind_of(b["label"]) == "needs" for b in blocks)
                or "**Needs you**" in answers.get(nid, {}).get("prompt", "")
            ),
            "answer": answer,
            "answerPrompt": answers.get(nid, {}).get("prompt"),
            "comments": comments_in(body),
            "body": body,
            "touches": [dict(t) for t in n.touches],
        })
        if n.parent is not None:
            edges_out.append({"from": n.parent, "to": nid, "kind": "contains"})
        for t in n.shapes:
            if t in parsed["nodes"]:
                edges_out.append({"from": nid, "to": t, "kind": "shapes"})
        # A wait, not a dependency (DL-469): the node holding the line waits on each target.
        for t in n.blocked_by:
            if t in parsed["nodes"]:
                edges_out.append({"from": nid, "to": t, "kind": "blocked_by"})
        for ch in n.changes:
            for t in ch["targets"]:
                if t in parsed["nodes"]:
                    edges_out.append({"from": nid, "to": t, "kind": "changes", "option": ch["option"]})
        for t in sorted({t for t in n.mentions if t != nid and t in parsed["nodes"]}):
            edges_out.append({"from": nid, "to": t, "kind": "mentions"})
    return {
        "nodes": nodes_out,
        "edges": edges_out,
        "check": {"ok": result["ok"], "counts": result["counts"], "problems": result["problems"]},
        "recFallbacks": fallbacks,
    }


def fallback_log(fallbacks: list[dict]) -> list[str]:
    """One line per node whose Recommended box does not show the file's own Rec line."""
    return [
        f"rec fallback: {(f['src'] + ' ') if f.get('src') else ''}{f['ident'] or f['id']} ({f['id']}): {f['reason']}"
        for f in fallbacks
    ]


# ---------------------------------------------------------------- several files


SLUG = re.compile(r"[^a-z0-9]+")


class Source:
    """One md the server serves: its key in node ids and writes, and its name on the page."""

    def __init__(self, store: "Store", label: str | None = None, key: str | None = None):
        self.store = store
        self.label = label or store.md.stem.replace("-", " ").replace("_", " ").capitalize()
        self.key = key or (SLUG.sub("-", self.label.lower()).strip("-") or "md")

    @property
    def file(self) -> str:
        return self.store.md.name


def sources_from(store: "Store | list[Source]") -> list[Source]:
    sources = [Source(store)] if isinstance(store, Store) else list(store)
    keys = [s.key for s in sources]
    if not sources or len(set(keys)) != len(keys):
        raise ValueError(f"each md needs its own name; got {keys}")
    if "both" in keys:
        raise ValueError("'both' is the page's name for every file at once; name the md something else")
    files = [s.store.md for s in sources]
    if len(set(files)) != len(files):
        raise ValueError("the same md was given twice")
    return sources


def target_source(sources: list[Source], src: Source, file: str) -> Source | None:
    """The served md a Touches plan link names: the file of that name beside the linking md."""
    want = (src.store.md.parent / file).resolve()
    return next((s for s in sources if s.store.md == want), None)


def ident_of(node: dict) -> str:
    return node["ident"] or node["title"]


def build_view(sources: list[Source], view: str) -> dict:
    """The page's graph: one md as it is, or every md side by side ("both").

    In "both" every id is prefixed `key:` so two files never share one, and
    the only edges between files are `touches`, from a Touches plan line to
    the node it names. Every node carries `src` (its md) and `local` (its id
    in that md); writes name both.
    """
    keys = [s.key for s in sources]
    if view != "both" and view not in keys:
        raise WriteRefused(HTTPStatus.NOT_FOUND, f"'{view}' is not a served md ({', '.join(keys)}, or both).")
    built: dict[str, dict] = {}
    hashes: dict[str, str] = {}
    for s in sources:
        data, h = s.store.read()
        g = build(data.decode("utf-8"), s.store.md.parent)
        for n in g["nodes"]:
            n["src"] = s.key
            n["local"] = n["id"]
            n["file"] = s.file
            n["touchedBy"] = []
        for f in g["recFallbacks"]:
            f["src"] = s.key
        built[s.key] = g
        hashes[s.key] = h
    # Who touches whom, across every served md, so a box names the far side even when one file is shown.
    by_local = {s.key: {n["local"]: n for n in built[s.key]["nodes"]} for s in sources}
    crossing: list[tuple[str, str, str, str]] = []
    for s in sources:
        for n in built[s.key]["nodes"]:
            for t in n["touches"]:
                far = target_source(sources, s, t["file"])
                t["src"] = far.key if far is not None else None
                hit = by_local[far.key].get(t["id"]) if far is not None else None
                t["title"] = hit["title"] if hit is not None else None
                if hit is not None:
                    hit["touchedBy"].append(
                        {"file": s.file, "id": n["local"], "src": s.key, "label": ident_of(n), "title": n["title"]}
                    )
                    crossing.append((s.key, n["local"], far.key, t["id"]))
    shown = sources if view == "both" else [s for s in sources if s.key == view]
    nodes: list[dict] = []
    edges: list[dict] = []
    fallbacks: list[dict] = []
    problems: list[str] = []
    counts: dict[str, int] = {}
    for s in shown:
        g = built[s.key]
        pre = (lambda i, k=s.key: f"{k}:{i}") if view == "both" else (lambda i: i)
        for n in g["nodes"]:
            nodes.append({
                **n,
                "id": pre(n["id"]),
                "parent": None if n["parent"] is None else pre(n["parent"]),
                # An option's `→ changes` targets live in the same md.
                "options": [{**o, "changes": [pre(c) for c in o["changes"]]} for o in n["options"]],
            })
        for e in g["edges"]:
            edges.append({**e, "from": pre(e["from"]), "to": pre(e["to"])})
        fallbacks.extend(g["recFallbacks"])
        problems.extend((f"{s.file}: {p}" if view == "both" else p) for p in g["check"]["problems"])
        for k, v in g["check"]["counts"].items():
            counts[k] = counts.get(k, 0) + v
    if view == "both":
        for a, an, b, bn in crossing:
            edges.append({"from": f"{a}:{an}", "to": f"{b}:{bn}", "kind": "touches"})
        counts["touches_drawn"] = len(crossing)
    first = shown[0]
    return {
        "nodes": nodes,
        "edges": edges,
        "check": {"ok": not problems, "counts": counts, "problems": problems},
        "recFallbacks": fallbacks,
        "hash": hashes[first.key],
        "hashes": hashes,
        "md": " + ".join(str(s.store.md) for s in shown),
        "view": view,
        "sources": [{"key": s.key, "label": s.label, "file": s.file, "hash": hashes[s.key]} for s in sources],
    }


# ---------------------------------------------------------------- writing


def node_span(lines: list[str], nid: str) -> tuple[int, int]:
    """(anchor index, index after the node's last content line)."""
    start = None
    for i, raw in enumerate(lines):
        m = ANCHOR_LINE.match(raw)
        if m and m.group(1) == nid:
            start = i
            break
    if start is None:
        raise WriteRefused(HTTPStatus.NOT_FOUND, f"No anchor for '{nid}' in the file.")
    end = len(lines)
    for j in range(start + 1, len(lines)):
        if ANCHOR_LINE.match(lines[j]):
            end = j
            break
        if lines[j].startswith("## ") and j > start + 2:
            end = j
            break
    last = end
    while last > start and lines[last - 1].strip() in ("", "---"):
        last -= 1
    return start, last


def clean_text(text: object) -> str:
    if not isinstance(text, str):
        raise WriteRefused(HTTPStatus.BAD_REQUEST, "The text is missing.")
    t = text.replace("\r\n", "\n").replace("\r", "\n").strip()
    if not t:
        raise WriteRefused(HTTPStatus.BAD_REQUEST, "The text is empty. Nothing was written.")
    if len(t) > MAX_TEXT:
        raise WriteRefused(HTTPStatus.BAD_REQUEST, f"The text is {len(t)} characters; the limit is {MAX_TEXT}. Nothing was written.")
    if any(k in t for k in ("→ changes", "**Shapes:**", "**Blocked by:**", "**Touches plan:**", '<a id="')):
        raise WriteRefused(
            HTTPStatus.BAD_REQUEST,
            "The text contains '→ changes', '**Shapes:**', '**Blocked by:**', '**Touches plan:**' or an anchor. The checker would read it as part of the graph. Reword it. Nothing was written.",
        )
    return t


def add_comment(text: str, nid: str, body: str) -> str:
    lines = text.split("\n")
    trailing_newline = text.endswith("\n")
    if trailing_newline:
        lines = lines[:-1]
    _, last = node_span(lines, nid)
    block = [""]
    parts = body.split("\n")
    block.append(f"> **{AUTHOR}, {now()}:** {parts[0]}")
    block.extend(f"> {p}" if p else ">" for p in parts[1:])
    new = lines[:last] + block + lines[last:]
    return "\n".join(new) + ("\n" if trailing_newline else "")


def add_choice(text: str, nid: str, option: str, title: str) -> str:
    lines = text.split("\n")
    trailing_newline = text.endswith("\n")
    if trailing_newline:
        lines = lines[:-1]
    try:
        start = lines.index('<a id="your-answers"></a>')
    except ValueError:
        raise WriteRefused(HTTPStatus.CONFLICT, "The file has no YOUR ANSWERS section. Nothing was written.")
    entry = None
    for i in range(start + 1, len(lines)):
        m = ANSWER_ENTRY.match(lines[i])
        if m and m.group(2) == nid:
            entry = i
            break
    if entry is None:
        raise WriteRefused(HTTPStatus.NOT_FOUND, f"YOUR ANSWERS has no line for {title}. Nothing was written.")
    label = lines[entry][1 : lines[entry].index("]")]
    what = "ok (the Rec)" if option == "ok" else f"**{option}** chosen"
    record = f"> {what} · [{label}](#{nid}) · {now()}"
    j = entry + 1
    if j < len(lines) and lines[j].startswith(">") and lines[j][1:].strip() == "":
        lines[j] = record
    else:
        while j < len(lines) and lines[j].startswith(">"):
            j += 1
        lines.insert(j, record)
    return "\n".join(lines) + ("\n" if trailing_newline else "")


def entry_lines(head: str, body: str | None) -> list[str]:
    """One `- ` entry: the head, the first line of the body, the rest indented under it."""
    if not body:
        return [f"- {head}"]
    parts = body.split("\n")
    return [f"- {head} {parts[0]}"] + [f"  {p}" if p else "" for p in parts[1:]]


def append_to_section(text: str, heading: str, intro: str, entry: list[str]) -> str:
    """Adds an entry at the end of a `## ` section, making the section once at the end of the file.

    The section ends at the next `## ` heading or anchor, so several such
    sections at the end of the file each keep their own entries.
    """
    out = text if text.endswith("\n") else text + "\n"
    lines = out.split("\n")[:-1]
    if heading not in lines:
        return out + f"\n---\n\n{heading}\n\n{intro}\n\n" + "\n".join(entry) + "\n"
    h = lines.index(heading)
    end = len(lines)
    for j in range(h + 1, len(lines)):
        if lines[j].startswith("## ") or ANCHOR_LINE.match(lines[j]):
            end = j
            break
    last = end
    while last > h + 1 and lines[last - 1].strip() in ("", "---"):
        last -= 1
    new = lines[:last] + [""] + entry + lines[last:]
    return "\n".join(new) + "\n"


def add_thought(text: str, body: str) -> str:
    return append_to_section(text, THOUGHTS_HEADING, THOUGHTS_INTRO, entry_lines(f"**{now()}:**", body))


def link_to(nid: str, nodes: dict) -> str:
    """`[F3](#f3)`: a decision by its id, a section by its title. Brackets are dropped from the text."""
    n = nodes[nid]
    title = n.title.split(" · ", 1)[0] if n.kind == "decision" and " · " in n.title else n.title
    return f"[{title.replace('[', '').replace(']', '')}](#{nid})"


def use_line(nodes: dict, option: str, value: str, before: str | None, item: str | None, focus: str | None) -> list[str]:
    name, values = OPTIONS[option]
    change = f"{values[before]} to {values[value]}" if before is not None else values[value]
    head = f"**{now()}** · **{name}** (`{option}`"
    head += f", {link_to(item, nodes)}): " if item else "): "
    head += change
    if focus:
        head += f" · in focus: {link_to(focus, nodes)}"
    return [f"- {head}"]


def build_line(nodes: dict, item: str | None, option: str | None, value: str | None, layout: str | None, note: str | None) -> list[str]:
    if item is not None:
        head = f"**{now()}** · {link_to(item, nodes)}"
        if layout:
            head += f" (seen in {OPTIONS['layout'][1][layout]})"
    else:
        name, values = OPTIONS[option]
        head = f"**{now()}** · option **{name}** (`{option}`"
        head += f", set to {values[value]})" if value else ")"
    return entry_lines(head + ":" if note else head, note)


def _node_arg(req: dict, key: str, nodes: dict, required: bool) -> str | None:
    v = req.get(key)
    if v is None and not required:
        return None
    if not isinstance(v, str) or v not in nodes:
        raise WriteRefused(HTTPStatus.NOT_FOUND, f"'{v}' is not a node in the file. Nothing was written.")
    return v


def _value_arg(req: dict, key: str, option: str, required: bool) -> str | None:
    v = req.get(key)
    if v is None and not required:
        return None
    values = OPTIONS[option][1]
    if not isinstance(v, str) or v not in values:
        raise WriteRefused(
            HTTPStatus.BAD_REQUEST,
            f"'{v}' is not a value of the option '{option}' ({', '.join(values)}). Nothing was written.",
        )
    return v


def _option_arg(req: dict) -> str:
    option = req.get("option")
    if not isinstance(option, str) or option not in OPTIONS:
        raise WriteRefused(HTTPStatus.BAD_REQUEST, f"'{option}' is not an option of the plan view. Nothing was written.")
    return option


def use_entry(req: dict, nodes: dict) -> list[str]:
    """Checks a use-log request and returns its line. Only known options, values and nodes pass."""
    option = _option_arg(req)
    value = _value_arg(req, "value", option, True)
    before = _value_arg(req, "from", option, False)
    item = _node_arg(req, "item", nodes, option in OPTION_NEEDS_ITEM)
    if option == "collapse" and not (item.startswith("sec-") and nodes[item].kind == "group"):
        raise WriteRefused(HTTPStatus.BAD_REQUEST, f"'{item}' is not a section. Nothing was written.")
    focus = _node_arg(req, "focus", nodes, False)
    return use_line(nodes, option, value, before, item, focus)


def build_entry(req: dict, nodes: dict) -> list[str]:
    """Checks a "This should be in Hylla" request: an item, or an option with its current value."""
    note_raw = req.get("note")
    note = None if note_raw is None or (isinstance(note_raw, str) and note_raw.strip() == "") else clean_text(note_raw)
    has_item = req.get("item") is not None
    has_option = req.get("option") is not None
    if has_item == has_option:
        raise WriteRefused(HTTPStatus.BAD_REQUEST, "Name one item or one option, not both or neither. Nothing was written.")
    if has_item:
        item = _node_arg(req, "item", nodes, True)
        layout = _value_arg(req, "layout", "layout", False)
        return build_line(nodes, item, None, None, layout, note)
    option = _option_arg(req)
    value = _value_arg(req, "value", option, False)
    return build_line(nodes, None, option, value, None, note)


# Pictures a box links to: raster images only. An SVG can carry script, and
# opened on its own it would run with this page's origin.
IMAGE_TYPES = {".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".webp": "image/webp"}
MAX_IMAGE = 15 * 1024 * 1024


def linked_image(md: Path, rel: object) -> tuple[bytes, str]:
    """A picture an md links to by a path relative to its own folder.

    Refused unless it is a raster image inside that folder (after symlinks), so
    the page can show a box's pictures and nothing else on disk.
    """
    if not isinstance(rel, str) or not rel or rel.startswith(("/", "\\")) or "\x00" in rel:
        raise WriteRefused(HTTPStatus.BAD_REQUEST, "Name a picture by its path from the md's folder.")
    base = md.parent.resolve()
    target = (base / rel).resolve()
    if base not in target.parents:
        raise WriteRefused(HTTPStatus.FORBIDDEN, "That path leaves the md's folder.")
    ctype = IMAGE_TYPES.get(target.suffix.lower())
    if ctype is None:
        raise WriteRefused(HTTPStatus.FORBIDDEN, f"Only pictures are served ({', '.join(sorted(IMAGE_TYPES))}).")
    if not target.is_file():
        raise WriteRefused(HTTPStatus.NOT_FOUND, f"No picture at {rel}.")
    if target.stat().st_size > MAX_IMAGE:
        raise WriteRefused(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, f"{rel} is larger than {MAX_IMAGE} bytes.")
    return target.read_bytes(), ctype


# Screenshots pasted or picked on the page: saved beside the md, linked from it.
PICTURE_DIR = Path(".hylla") / "evidence" / "planview-images"
UPLOAD_TYPES = {"image/png": ".png", "image/jpeg": ".jpg", "image/gif": ".gif", "image/webp": ".webp"}
MAX_UPLOAD = 10 * 1024 * 1024
# A picture travels as base64 inside JSON: a third larger, plus room for the other fields.
MAX_BODY = MAX_UPLOAD * 4 // 3 + 64 * 1024


def megabytes(n: int) -> str:
    return f"{n / (1024 * 1024):.1f} MB"


def is_picture(raw: bytes, ext: str) -> bool:
    """True when the bytes start the way that picture type always does; a name or a stated type proves nothing."""
    if ext == ".png":
        return raw.startswith(b"\x89PNG\r\n\x1a\n")
    if ext == ".jpg":
        return raw.startswith(b"\xff\xd8\xff")
    if ext == ".gif":
        return raw.startswith((b"GIF87a", b"GIF89a"))
    if ext == ".webp":
        return raw[:4] == b"RIFF" and raw[8:12] == b"WEBP"
    return False


def save_picture(md: Path, req: dict) -> str:
    """Saves a pasted or picked picture under PICTURE_DIR beside the md; returns its path from the md's folder.

    Refused, with nothing saved, unless it is a png, jpg, gif or webp whose
    bytes match its type, and no larger than MAX_UPLOAD.
    """
    ctype = req.get("type")
    if not isinstance(ctype, str) or ctype not in UPLOAD_TYPES:
        raise WriteRefused(
            HTTPStatus.UNSUPPORTED_MEDIA_TYPE,
            f"Only png, jpg, gif or webp pictures are saved; this one is '{ctype}'. Nothing was saved.",
        )
    data = req.get("data")
    if not isinstance(data, str) or not data:
        raise WriteRefused(HTTPStatus.BAD_REQUEST, "The picture is missing. Nothing was saved.")
    try:
        raw = base64.b64decode(data, validate=True)
    except (binascii.Error, ValueError):
        raise WriteRefused(HTTPStatus.BAD_REQUEST, "The picture did not arrive whole (bad base64). Nothing was saved.")
    if len(raw) > MAX_UPLOAD:
        raise WriteRefused(
            HTTPStatus.REQUEST_ENTITY_TOO_LARGE,
            f"The picture is {megabytes(len(raw))}. The limit is {megabytes(MAX_UPLOAD)}. Nothing was saved.",
        )
    ext = UPLOAD_TYPES[ctype]
    if not is_picture(raw, ext):
        raise WriteRefused(
            HTTPStatus.UNSUPPORTED_MEDIA_TYPE,
            f"That file is not a {ext[1:]} picture: its bytes say otherwise. Only png, jpg, gif or webp pictures are saved. Nothing was saved.",
        )
    base = md.parent.resolve()
    folder = base / PICTURE_DIR
    folder.mkdir(parents=True, exist_ok=True)
    if base not in folder.resolve().parents:
        raise WriteRefused(HTTPStatus.FORBIDDEN, f"{PICTURE_DIR} leaves the md's folder (a symlink). Nothing was saved.")
    name = f"{dt.datetime.now():%Y-%m-%d-%H%M%S}-{secrets.token_hex(3)}{ext}"
    with open(folder / name, "xb") as fh:
        fh.write(raw)
        fh.flush()
        os.fsync(fh.fileno())
    return f"{PICTURE_DIR.as_posix()}/{name}"


def phone_link(client_ip: str, token: str | None, lan_host: str | None, port: int, path: str = "/") -> str | None:
    """The phone URL, for the page on this Mac only: never sent to a request that came over the LAN or tailnet."""
    if token is None or lan_host is None or client_ip != HOST:
        return None
    return f"http://{lan_host}:{port}{path}?token={token}"


def serve_authority(serve_host: str, serve_port: int) -> str:
    """The Host a browser sends for `tailscale serve`'s HTTPS: no port on 443, as browsers omit it."""
    return serve_host if serve_port == 443 else f"{serve_host}:{serve_port}"


def serve_link(token: str, serve_host: str, serve_port: int, path: str = "/") -> str:
    return f"https://{serve_authority(serve_host, serve_port)}{path}?token={token}"


def magicdns_host(raw: str) -> str:
    """A MagicDNS name, lower case and without the trailing dot; anything else is refused."""
    name = raw.strip().rstrip(".").lower()
    if not MAGICDNS.match(name):
        raise ValueError(f"'{raw}' is not a MagicDNS name (<machine>.<tailnet>.ts.net)")
    return name


def magicdns_name() -> str:
    """This Mac's MagicDNS name, from `tailscale status --json` (Self.DNSName). Reads only."""
    exe = shutil.which("tailscale")
    if exe is None:
        raise OSError("the tailscale CLI is not on PATH")
    try:
        out = subprocess.run([exe, "status", "--json"], capture_output=True, text=True, timeout=10, check=True).stdout
        raw = json.loads(out)["Self"]["DNSName"]
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as exc:
        raise OSError(f"cannot read Self.DNSName from 'tailscale status --json': {exc}") from exc
    if not isinstance(raw, str) or not raw:
        raise OSError("'tailscale status --json' has no Self.DNSName; is MagicDNS on?")
    try:
        return magicdns_host(raw)
    except ValueError as exc:
        raise OSError(str(exc)) from exc


class Store:
    def __init__(self, md: Path):
        self.md = Path(md).resolve()
        self.lock = threading.Lock()

    def read(self) -> tuple[bytes, str]:
        data = self.md.read_bytes()
        return data, sha(data)

    def tmp_dir(self) -> Path:
        TMP_DIR.mkdir(exist_ok=True)
        if os.stat(TMP_DIR).st_dev == os.stat(self.md.parent).st_dev:
            return TMP_DIR
        return self.md.parent

    def write(self, expected_hash: object, change) -> str:
        if not isinstance(expected_hash, str) or not expected_hash:
            raise WriteRefused(HTTPStatus.BAD_REQUEST, "The page sent no file hash. Reload and try again.")
        with self.lock:
            data, current = self.read()
            if current != expected_hash:
                raise WriteRefused(
                    HTTPStatus.CONFLICT,
                    f"{self.md.name} changed on disk since this page loaded it. Nothing was written. Reload, check the change, then try again.",
                )
            old = data.decode("utf-8")
            new = change(old)
            base = self.md.parent
            before = {LINE_PREFIX.sub("", p) for p in check(parse(old), old, base)["problems"]}
            after = check(parse(new), new, base)["problems"]
            fresh = [p for p in after if LINE_PREFIX.sub("", p) not in before]
            if fresh:
                raise WriteRefused(
                    HTTPStatus.UNPROCESSABLE_ENTITY,
                    "That write would break the file's checks. Nothing was written.",
                    fresh,
                )
            raw = new.encode("utf-8")
            mode = stat.S_IMODE(os.stat(self.md).st_mode)
            fd, tmp = tempfile.mkstemp(prefix=".planview-", suffix=".md", dir=self.tmp_dir())
            try:
                with os.fdopen(fd, "wb") as fh:
                    fh.write(raw)
                    fh.flush()
                    os.fsync(fh.fileno())
                os.chmod(tmp, mode)
                # Last look before the swap: an editor that saved during the check above loses nothing.
                if sha(self.md.read_bytes()) != current:
                    raise WriteRefused(HTTPStatus.CONFLICT, f"{self.md.name} changed on disk while saving. Nothing was written. Reload and try again.")
                os.replace(tmp, self.md)
            finally:
                if os.path.exists(tmp):
                    os.unlink(tmp)
            return sha(raw)


# ---------------------------------------------------------------- HTTP


def lan_address() -> str:
    """The address this Mac uses on its LAN. A UDP connect sends no packet; it only picks the route."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.connect(("192.0.2.1", 9))  # TEST-NET-1: never routed anywhere real
        addr = s.getsockname()[0]
    if addr.startswith("127.") or addr == "0.0.0.0":
        raise OSError("no LAN address: the Mac is not on a network")
    return addr


def bind_address(raw: str) -> str:
    """An address --bind may listen on: 127.0.0.1, or one inside the tailnet block.

    Everything else is refused, loudly: 0.0.0.0 opens every interface, and a
    Wi-Fi or LAN address lets anyone on that network reach the server.
    """
    try:
        ip = ipaddress.ip_address(raw.strip())
    except ValueError:
        raise ValueError(f"'{raw}' is not an IP address") from None
    if ip.is_unspecified:
        raise ValueError(f"{raw} listens on every interface; name 127.0.0.1 and the tailnet address instead")
    if ip.version != 4:
        raise ValueError(f"{raw} is not IPv4; only 127.0.0.1 and tailnet addresses ({TAILNET}) are bound")
    if str(ip) == HOST:
        return HOST
    if ip not in TAILNET:
        raise ValueError(
            f"{raw} is neither 127.0.0.1 nor a tailnet address ({TAILNET}); a Wi-Fi or LAN address is refused"
        )
    return str(ip)


def tailnet_address() -> str:
    """This Mac's one Tailscale IPv4 address: from the tailscale CLI, else from a utun interface.

    Reads only; changes no Tailscale or system setting. Anything but exactly
    one address in the tailnet block is an error, never a guess.
    """
    found: list[str] = []
    exe = shutil.which("tailscale")
    try:
        if exe is not None:
            out = subprocess.run([exe, "ip", "-4"], capture_output=True, text=True, timeout=10, check=True).stdout
            found = [ln.strip() for ln in out.splitlines() if ln.strip()]
        else:
            out = subprocess.run(["ifconfig"], capture_output=True, text=True, timeout=10, check=True).stdout
            iface = ""
            for ln in out.splitlines():
                if ln and not ln[0].isspace():
                    iface = ln.split(":", 1)[0]
                    continue
                parts = ln.split()
                if iface.startswith("utun") and len(parts) >= 2 and parts[0] == "inet":
                    found.append(parts[1])
    except (OSError, subprocess.SubprocessError) as exc:
        raise OSError(f"cannot read the tailnet address ({'tailscale ip -4' if exe else 'ifconfig'}): {exc}") from exc
    inside = []
    for a in found:
        try:
            if ipaddress.ip_address(a) in TAILNET:
                inside.append(a)
        except ValueError:
            continue
    if len(inside) != 1:
        raise OSError(f"expected one tailnet address in {TAILNET}, found {inside or 'none'}; is Tailscale up?")
    return bind_address(inside[0])


def make_handler(
    store: Store | list[Source],
    port: int,
    token: str | None = None,
    lan_host: str | None = None,
    dist: Path = WEB_DIST,
    *,
    tailnet: tuple[str, ...] = (),
    graph_dist: Path | None = None,
    serve_host: str | None = None,
    serve_port: int = 443,
):
    """`store` is one md, or every served md in page order (the first is the default view).

    `tailnet` names the extra addresses --tailnet/--bind listen on: a request
    over them needs `token`, one from 127.0.0.1 does not. With `lan_host`
    (--lan) every request needs it, as before. With `serve_host`
    (--behind-tailscale-serve, the MagicDNS name) every request needs it too,
    since `tailscale serve` delivers the tailnet's requests from 127.0.0.1.
    """
    sources = sources_from(store)
    by_key = {s.key: s for s in sources}
    loopback_hosts = {f"127.0.0.1:{port}", f"localhost:{port}"}
    allowed_hosts = set(loopback_hosts)
    logged: dict[str, list[str] | None] = {"fallbacks": None}
    logged_lock = threading.Lock()
    if lan_host is not None and tailnet:
        raise ValueError("--lan and --tailnet/--bind cannot be combined")
    if tailnet and token is None:
        raise ValueError("a tailnet address needs a token")
    if serve_host is not None:
        if lan_host is not None or tailnet:
            raise ValueError("--behind-tailscale-serve listens on 127.0.0.1 only; it cannot be combined with --lan, --tailnet or --bind")
        if token is None:
            raise ValueError("--behind-tailscale-serve needs a token")
        if not 1 <= serve_port <= 65535:
            raise ValueError(f"the tailscale serve port {serve_port} is not a TCP port")
        serve_host = magicdns_host(serve_host)
        allowed_hosts.add(serve_authority(serve_host, serve_port))
    if lan_host is not None:
        allowed_hosts.add(f"{lan_host}:{port}")
    for h in tailnet:
        allowed_hosts.add(f"{h}:{port}")
    phone_host = lan_host if lan_host is not None else (tailnet[0] if tailnet else None)
    network = "lan" if lan_host is not None else ("tailnet" if tailnet or serve_host is not None else None)

    class Handler(BaseHTTPRequestHandler):
        server_version = "planview/1"

        def log_message(self, fmt: str, *args) -> None:
            # The token rides in the first URL a phone opens; keep it out of the log.
            line = fmt % args
            if token is not None:
                line = line.replace(token, "<token>")
            sys.stderr.write("%s %s\n" % (self.log_date_time_string(), line))

        def send_json(self, status: int, payload: dict) -> None:
            raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(raw)

        def host_ok(self) -> bool:
            if self.headers.get("Host") not in allowed_hosts:
                where = " and ".join([
                    "127.0.0.1",
                    *([lan_host] if lan_host else []),
                    *tailnet,
                    *([serve_authority(serve_host, serve_port)] if serve_host else []),
                ])
                self.send_json(HTTPStatus.FORBIDDEN, {"error": f"Wrong Host header; this server answers {where} only."})
                return False
            return True

        def forwarded(self) -> bool:
            """True when a proxy (`tailscale serve` or any other) relayed this request."""
            return any(self.headers.get(h) is not None for h in FORWARD_HEADERS)

        def from_this_mac(self) -> bool:
            """The Mac's own browser: from 127.0.0.1, by a loopback Host, through no proxy."""
            return (
                self.client_address[0] == HOST
                and self.headers.get("Host") in loopback_hosts
                and not self.forwarded()
            )

        def token_from_query(self) -> str | None:
            query = urllib.parse.urlsplit(self.path).query
            values = urllib.parse.parse_qs(query).get("token")
            return values[0] if values else None

        def token_ok(self) -> bool:
            """The token, in the URL, a header, or the cookie the first page set.

            With --lan or --behind-tailscale-serve every request needs it. With
            --tailnet/--bind only a request from elsewhere does: the Mac's own
            browser can read the md anyway. A proxied request is never the Mac's own.
            """
            if token is None:
                return True
            if tailnet and serve_host is None and self.from_this_mac():
                return True
            offered: list[str] = []
            q = self.token_from_query()
            if q is not None:
                offered.append(q)
            h = self.headers.get("X-Planview-Token")
            if h is not None:
                offered.append(h)
            raw_cookie = self.headers.get("Cookie")
            if raw_cookie:
                jar = http.cookies.SimpleCookie()
                try:
                    jar.load(raw_cookie)
                except http.cookies.CookieError:
                    jar = http.cookies.SimpleCookie()
                if TOKEN_COOKIE in jar:
                    offered.append(jar[TOKEN_COOKIE].value)
            if any(hmac.compare_digest(o.encode("utf-8"), token.encode("utf-8")) for o in offered):
                return True
            self.send_json(HTTPStatus.FORBIDDEN, {"error": "No valid token. Open the URL the server printed."})
            return False

        def do_GET(self) -> None:  # noqa: N802
            if not self.host_ok() or not self.token_ok():
                return
            path = self.path.split("?", 1)[0]
            if path == "/api/graph":
                query = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
                view = (query.get("view") or [sources[0].key])[0]
                try:
                    payload = build_view(sources, view)
                except WriteRefused as exc:
                    self.send_json(exc.status, {"error": exc.message})
                    return
                lines = fallback_log(payload["recFallbacks"])
                with logged_lock:
                    fresh = lines != logged["fallbacks"]
                    logged["fallbacks"] = lines
                if fresh:
                    # Once per change, not per request: which boxes show the Rec option instead of the Rec line.
                    sys.stderr.write(f"planview: {len(lines)} Recommended boxes fall back\n")
                    for ln in lines:
                        sys.stderr.write(f"planview: {ln}\n")
                self.send_json(HTTPStatus.OK, payload)
                return
            if path == "/api/hash":
                hashes = {s.key: s.store.read()[1] for s in sources}
                self.send_json(HTTPStatus.OK, {"hash": hashes[sources[0].key], "hashes": hashes})
                return
            if path == "/api/phone":
                # Only the Mac's own page gets the links; a proxied request never does.
                local = self.from_this_mac()
                if serve_host is not None:
                    url = serve_link(token, serve_host, serve_port) if local else None
                    graph = serve_link(token, serve_host, serve_port, GRAPH_PREFIX) if local and graph_dist is not None else None
                else:
                    client = self.client_address[0] if local else "remote"
                    url = phone_link(client, token, phone_host, port)
                    graph = phone_link(client, token, phone_host, port, GRAPH_PREFIX) if graph_dist is not None else None
                self.send_json(HTTPStatus.OK, {"url": url, "graph": graph, "network": network if local else None})
                return
            if path == "/graph":
                # The page fetches its data by a relative URL, which only resolves under /graph/.
                query = urllib.parse.urlsplit(self.path).query
                self.send_response(HTTPStatus.FOUND)
                self.send_header("Location", GRAPH_PREFIX + (f"?{query}" if query else ""))
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if path.startswith(GRAPH_PREFIX):
                self.serve_graph(path[len(GRAPH_PREFIX):])
                return
            if path == "/api/file":
                query = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
                src = (query.get("src") or [sources[0].key])[0]
                try:
                    if src not in by_key:
                        raise WriteRefused(HTTPStatus.NOT_FOUND, f"'{src}' is not a served md.")
                    raw, ctype = linked_image(by_key[src].store.md, (query.get("path") or [None])[0])
                except WriteRefused as exc:
                    self.send_json(exc.status, {"error": exc.message})
                    return
                self.send_response(HTTPStatus.OK)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(raw)))
                self.send_header("Cache-Control", "no-store")
                self.send_header("X-Content-Type-Options", "nosniff")
                self.end_headers()
                self.wfile.write(raw)
                return
            self.serve_static(path)

        def serve_static(self, path: str) -> None:
            if not dist.is_dir():
                self.send_json(HTTPStatus.INTERNAL_SERVER_ERROR, {"error": f"No built web app at {dist}. Run: pnpm --dir {HERE / 'web'} build"})
                return
            rel = path.lstrip("/") or "index.html"
            target = (dist / rel).resolve()
            if dist.resolve() not in target.parents and target != dist.resolve():
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "not found"})
                return
            if not target.is_file():
                target = dist / "index.html"
            self.send_file(target)

        def serve_graph(self, rel: str) -> None:
            """The graph prototype's build: its one page, and the files beside it, nothing else."""
            if graph_dist is None:
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "No graph prototype on this server. Start it with --graph-dist <its build>."})
                return
            root = graph_dist.resolve()
            if not (root / GRAPH_PAGE).is_file():
                self.send_json(HTTPStatus.INTERNAL_SERVER_ERROR, {"error": f"No graph prototype build at {root} (no {GRAPH_PAGE}). Build it first."})
                return
            name = urllib.parse.unquote(rel) or GRAPH_PAGE
            if "\x00" in name:
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "not found"})
                return
            target = (root / name).resolve()
            if root not in target.parents or not target.is_file():
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "not found"})
                return
            if target.suffix == ".html" and target != root / GRAPH_PAGE:
                # The build also holds the app's own windows, which need the desktop app's backend.
                self.send_json(HTTPStatus.NOT_FOUND, {"error": f"Only the graph prototype ({GRAPH_PREFIX}) is served here."})
                return
            self.send_file(target)

        def send_file(self, target: Path) -> None:
            raw = target.read_bytes()
            ctype = mimetypes.guess_type(target.name)[0] or "application/octet-stream"
            self.send_response(HTTPStatus.OK)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(raw)))
            self.send_header("Cache-Control", "no-store")
            if token is not None and self.token_from_query() is not None:
                # The page's own script, style and API requests then carry the token
                # without it being written into any URL the page builds.
                # Over `tailscale serve` the browser is on HTTPS: keep the cookie off plain HTTP.
                secure = "; Secure" if (self.headers.get("X-Forwarded-Proto") or "").lower() == "https" else ""
                self.send_header(
                    "Set-Cookie", f"{TOKEN_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict{secure}"
                )
            self.end_headers()
            self.wfile.write(raw)

        def do_POST(self) -> None:  # noqa: N802
            if not self.host_ok() or not self.token_ok():
                return
            if not (self.headers.get("Content-Type") or "").startswith("application/json"):
                self.send_json(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, {"error": "Send JSON."})
                return
            try:
                length = int(self.headers.get("Content-Length") or "0")
                if length > MAX_BODY:
                    self.send_json(
                        HTTPStatus.REQUEST_ENTITY_TOO_LARGE,
                        {"error": f"The request is {megabytes(length)}. The limit is {megabytes(MAX_BODY)} (a picture: {megabytes(MAX_UPLOAD)}). Nothing was saved."},
                    )
                    self.close_connection = True
                    return
                req = json.loads(self.rfile.read(length).decode("utf-8") or "{}")
                if not isinstance(req, dict):
                    raise ValueError("body is not an object")
            except (ValueError, UnicodeDecodeError) as exc:
                self.send_json(HTTPStatus.BAD_REQUEST, {"error": f"Bad request body: {exc}"})
                return
            path = self.path.split("?", 1)[0]
            if path == "/api/picture":
                try:
                    src = req.get("src", sources[0].key)
                    if not isinstance(src, str) or src not in by_key:
                        raise WriteRefused(HTTPStatus.NOT_FOUND, f"'{src}' is not a served md. Nothing was saved.")
                    saved = save_picture(by_key[src].store.md, req)
                except WriteRefused as exc:
                    self.send_json(exc.status, {"error": exc.message})
                    return
                self.send_json(HTTPStatus.OK, {"ok": True, "path": saved})
                return
            try:
                new_hash = self.dispatch(path, req)
            except WriteRefused as exc:
                self.send_json(exc.status, {"error": exc.message, "problems": exc.problems})
                return
            if new_hash is None:
                self.send_json(HTTPStatus.NOT_FOUND, {"error": "No such endpoint."})
                return
            self.send_json(HTTPStatus.OK, {"ok": True, "hash": new_hash})

        def refuse_method(self) -> None:
            if not self.host_ok() or not self.token_ok():
                return
            self.send_json(HTTPStatus.METHOD_NOT_ALLOWED, {"error": "GET or POST only."})

        do_HEAD = do_PUT = do_PATCH = do_DELETE = do_OPTIONS = refuse_method  # noqa: N815

        def dispatch(self, path: str, req: dict) -> str | None:
            if path not in ("/api/comment", "/api/choose", "/api/thought", "/api/use", "/api/build"):
                return None
            # Every write goes into the md it names: the node's own file, or for a
            # thought or a use-log line, the file the page sends. None = the first.
            src = req.get("src", sources[0].key)
            if not isinstance(src, str) or src not in by_key:
                raise WriteRefused(
                    HTTPStatus.NOT_FOUND,
                    f"'{src}' is not a served md ({', '.join(by_key)}). Nothing was written.",
                )
            store = by_key[src].store
            data, _ = store.read()
            nodes = parse(data.decode("utf-8"))["nodes"]
            if path == "/api/thought":
                body = clean_text(req.get("text"))
                return store.write(req.get("hash"), lambda t: add_thought(t, body))
            if path == "/api/use":
                entry = use_entry(req, nodes)
                return store.write(req.get("hash"), lambda t: append_to_section(t, USE_HEADING, USE_INTRO, entry))
            if path == "/api/build":
                entry = build_entry(req, nodes)
                return store.write(req.get("hash"), lambda t: append_to_section(t, BUILD_HEADING, BUILD_INTRO, entry))
            nid = req.get("id")
            if not isinstance(nid, str) or nid not in nodes:
                raise WriteRefused(HTTPStatus.NOT_FOUND, f"'{nid}' is not a node in the file.")
            if path == "/api/comment":
                body = clean_text(req.get("text"))
                return store.write(req.get("hash"), lambda t: add_comment(t, nid, body))
            option = req.get("option")
            if not isinstance(option, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 .\-]{0,60}", option):
                raise WriteRefused(HTTPStatus.BAD_REQUEST, "The option label is missing or not plain text.")
            if option != "ok":
                known = {o["label"] for o in next(n for n in build(data.decode("utf-8"))["nodes"] if n["id"] == nid)["options"]}
                if option not in known:
                    raise WriteRefused(HTTPStatus.BAD_REQUEST, f"'{option}' is not an option of {nodes[nid].title}.")
            return store.write(req.get("hash"), lambda t: add_choice(t, nid, option, nodes[nid].title))

    return Handler


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Plan view: md files as graphs, on 127.0.0.1 only unless --lan, --tailnet or --bind.")
    ap.add_argument(
        "--md",
        required=True,
        action="append",
        help="an md to read and append to, as PATH or Label=PATH; give it again for a second file, served as its own graph",
    )
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument(
        "--lan",
        action="store_true",
        help="also listen on this Mac's LAN address, for a phone on the same network; every request then needs the printed token",
    )
    ap.add_argument(
        "--tailnet",
        action="store_true",
        help="also listen on this Mac's Tailscale address (100.64.0.0/10); requests over it need the printed token",
    )
    ap.add_argument(
        "--bind",
        action="append",
        default=[],
        metavar="ADDR",
        help="also listen on ADDR: 127.0.0.1 or a tailnet address only; 0.0.0.0 and LAN addresses are refused",
    )
    ap.add_argument(
        "--behind-tailscale-serve",
        action="store_true",
        help="listen on 127.0.0.1 only, for 'tailscale serve' to forward the tailnet's HTTPS here; every request, this Mac's included, then needs the printed token",
    )
    ap.add_argument(
        "--serve-port",
        type=int,
        default=443,
        metavar="PORT",
        help="with --behind-tailscale-serve: the tailnet HTTPS port 'tailscale serve' listens on (its --https value; default 443)",
    )
    ap.add_argument("--dist", type=Path, default=WEB_DIST, help="the built web app to serve (default: web/dist)")
    ap.add_argument(
        "--graph-dist",
        type=Path,
        default=None,
        help="the graph prototype's vite build (built with --base /graph/), served under /graph/",
    )
    args = ap.parse_args(argv)
    if args.lan and (args.tailnet or args.bind):
        print("error: --lan cannot be combined with --tailnet or --bind", file=sys.stderr)
        return 2
    if args.behind_tailscale_serve and (args.lan or args.tailnet or args.bind):
        print(
            "error: --behind-tailscale-serve listens on 127.0.0.1 only; it cannot be combined with --lan, --tailnet or --bind",
            file=sys.stderr,
        )
        return 2
    if args.serve_port != 443 and not args.behind_tailscale_serve:
        print("error: --serve-port needs --behind-tailscale-serve", file=sys.stderr)
        return 2
    if not 1 <= args.serve_port <= 65535:
        print(f"error: --serve-port {args.serve_port} is not a TCP port", file=sys.stderr)
        return 2
    tailnet: list[str] = []
    try:
        for raw in args.bind:
            addr = bind_address(raw)
            if addr != HOST and addr not in tailnet:
                tailnet.append(addr)
    except ValueError as exc:
        print(f"error: --bind: {exc}", file=sys.stderr)
        return 2
    if args.tailnet:
        try:
            addr = tailnet_address()
        except OSError as exc:
            print(f"error: --tailnet: {exc}", file=sys.stderr)
            return 2
        if addr not in tailnet:
            tailnet.append(addr)
    sources: list[Source] = []
    for spec in args.md:
        label, sep, raw = spec.partition("=")
        if not sep:
            label, raw = "", spec
        md = Path(raw).resolve()
        if not md.is_file():
            print(f"error: {md} is not a file", file=sys.stderr)
            return 2
        sources.append(Source(Store(md), label.strip() or None))
    try:
        sources_from(sources)
    except ValueError as exc:
        print(f"error: --md: {exc}", file=sys.stderr)
        return 2
    token: str | None = None
    lan_host: str | None = None
    if args.lan:
        try:
            lan_host = lan_address()
        except OSError as exc:
            print(f"error: --lan: {exc}", file=sys.stderr)
            return 2
        token = secrets.token_urlsafe(24)
    if tailnet:
        token = secrets.token_urlsafe(24)
    serve_host: str | None = None
    if args.behind_tailscale_serve:
        try:
            serve_host = magicdns_name()
        except OSError as exc:
            print(f"error: --behind-tailscale-serve: {exc}", file=sys.stderr)
            return 2
        token = secrets.token_urlsafe(24)
    graph_dist = args.graph_dist.resolve() if args.graph_dist is not None else None
    handler = make_handler(
        sources,
        args.port,
        token,
        lan_host,
        args.dist.resolve(),
        tailnet=tuple(tailnet),
        graph_dist=graph_dist,
        serve_host=serve_host,
        serve_port=args.serve_port,
    )
    listen = [HOST, *([lan_host] if lan_host is not None else []), *tailnet]
    if serve_host is not None and listen != [HOST]:
        # The mode's whole promise: nothing but loopback listens; tailscale serve does the rest.
        print(f"error: --behind-tailscale-serve would listen on {listen}; 127.0.0.1 only", file=sys.stderr)
        return 2
    servers: list[ThreadingHTTPServer] = []
    for addr in listen:
        try:
            servers.append(ThreadingHTTPServer((addr, args.port), handler))
        except OSError as exc:
            print(f"error: cannot listen on {addr}:{args.port}: {exc}", file=sys.stderr)
            for s in servers:
                s.server_close()
            return 2
    for s in sources:
        print(f"planview: {s.label} ({s.key}): md={s.store.md}  sha256={s.store.read()[1][:12]}", flush=True)
    graph_note = f"  ·  graph: {GRAPH_PREFIX}" if graph_dist is not None else ""
    if token is None:
        print(f"planview: http://{HOST}:{args.port}  (this Mac only){graph_note}", flush=True)
    elif serve_host is not None:
        # The one line that carries the token. This Mac needs it too: tailscale serve's requests also come from 127.0.0.1.
        print(
            f"planview: this Mac: http://{HOST}:{args.port}/?token={token}  ·  phone: {serve_link(token, serve_host, args.serve_port)}"
            + (f"  ·  phone graph: {serve_link(token, serve_host, args.serve_port, GRAPH_PREFIX)}" if graph_dist is not None else ""),
            flush=True,
        )
        print(
            f"planview: listening on {HOST} only, for 'tailscale serve --https={args.serve_port}' to forward to. "
            "Anyone on your tailnet with the phone link can read and write the md. Stop the server when done.",
            flush=True,
        )
    elif tailnet:
        # The one line that carries the token, as with --lan.
        print(
            f"planview: this Mac: http://{HOST}:{args.port}/ (no token needed)  ·  phone: http://{tailnet[0]}:{args.port}/?token={token}"
            + (f"  ·  phone graph: http://{tailnet[0]}:{args.port}{GRAPH_PREFIX}?token={token}" if graph_dist is not None else ""),
            flush=True,
        )
        print(
            f"planview: listening on {', '.join([HOST, *tailnet])} only. Anyone on your tailnet with the phone link can read and write the md. Stop the server when done.",
            flush=True,
        )
    else:
        # The one line that carries the token. The page on this Mac shows the
        # phone link too ("Open on phone"); no other log line names the token.
        print(
            f"planview: this Mac: http://{HOST}:{args.port}/?token={token}  ·  phone: http://{lan_host}:{args.port}/?token={token}",
            flush=True,
        )
        print("planview: anyone on this network with the phone link can read and write the md. Stop the server when done.", flush=True)
    threads = [threading.Thread(target=s.serve_forever, daemon=True) for s in servers[1:]]
    for t in threads:
        t.start()
    try:
        servers[0].serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        for s in servers[1:]:
            s.shutdown()
        for s in servers:
            s.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
