"""Parse PLANNING.md into a graph and check it. Python standard library only.

The format is described in EDGES.md beside this file. The server imports
`parse` so the checker and the server can never read the file two ways.

Run:  python3 -B edges.py <PLANNING.md> [--json]
Exit 0 only when every check passes; any failure is printed and exits 1.
A `**Touches plan:**` line links into another md beside this one; the check
reads that file and refuses a link to an anchor it does not hold.
"""

from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

ANCHOR = re.compile(r'^<a id="([^"]+)"></a>\s*$')
HEADING = re.compile(r"^(#{2,3}) (.+?)\s*$")
LINK = re.compile(r"\[([^\]]+)\]\(#([^)\s]+)\)")
SHAPES = re.compile(r"^(?:- )?\*\*Shapes:\*\*\s*(.*)$")
BLOCKED_BY = re.compile(r"^(?:- )?\*\*Blocked by:\*\*\s*(.*)$")
# Where a node of one md meets a node of another: the only edge that crosses files.
TOUCHES = re.compile(r"^(?:- )?\*\*Touches plan:\*\*\s*(.*)$")
# `[B4](PLANNING.md#b4)`: a file beside this one, never a path that climbs out of its folder.
FILE_LINK = re.compile(r"\[([^\]]+)\]\(([A-Za-z0-9][A-Za-z0-9._-]*\.md)#([^)\s]+)\)")
CHANGES = re.compile(r"→ changes ((?:\[[^\]]+\]\(#[^)\s]+\)(?:,\s*)?)+)\s*$")
OPTION = re.compile(r"\*\*([^*]+)\*\*")
UNBLOCKS_LINE = re.compile(r"^- \*\*Unblocks:?\*\*")

# The answer store: links, not a node of the tree.
REFERENCE_GROUPS = {"your-answers"}
ROOT = "whole-picture"
SPINE = "four-four"
# Read-first pages: the goal, the base, and the look-ups. Context, never a choice;
# the look-ups hang off the whole picture beside the 4/4.
LOOKUPS = ("map", "build-order", "already-decided", "how-to-use")
CONTEXT = {ROOT, SPINE, *LOOKUPS}


@dataclass
class Node:
    id: str
    kind: str  # "context", "group" (a section) or "decision"
    title: str
    line: int
    parent: str | None = None
    shapes: list[str] = field(default_factory=list)
    shapes_lines: int = 0
    # A wait, not a dependency (DL-469): never part of the up/down axis, never a level.
    blocked_by: list[str] = field(default_factory=list)
    # {"file", "id", "label"}: a node in another md this one meets.
    touches: list[dict] = field(default_factory=list)
    changes: list[dict] = field(default_factory=list)
    mentions: list[str] = field(default_factory=list)
    body: list[str] = field(default_factory=list)


def parse(text: str) -> dict:
    lines = text.splitlines()
    nodes: dict[str, Node] = {}
    order: list[str] = []
    anchors: dict[str, int] = {}
    links: list[tuple[int, str]] = []
    problems: list[str] = []

    current: Node | None = None
    current_group: str | None = None
    i = 0
    while i < len(lines):
        raw = lines[i]
        lineno = i + 1
        for _, target in LINK.findall(raw):
            links.append((lineno, target))
        m = ANCHOR.match(raw)
        if m:
            aid = m.group(1)
            if aid in anchors:
                problems.append(f"line {lineno}: anchor '{aid}' defined twice")
            anchors[aid] = lineno
            j = i + 1
            while j < len(lines) and not lines[j].strip():
                j += 1
            h = HEADING.match(lines[j]) if j < len(lines) else None
            if h is None:
                problems.append(f"line {lineno}: anchor '{aid}' is not followed by a ## or ### heading")
                current = None
                i += 1
                continue
            kind = "group" if len(h.group(1)) == 2 else "decision"
            if aid in REFERENCE_GROUPS:
                current = None
                current_group = None
                i = j + 1
                continue
            node = Node(id=aid, kind=kind, title=h.group(2), line=lineno)
            if kind == "group":
                # Every other `##` with an anchor is a section of decisions.
                if aid in CONTEXT:
                    node.kind = "context"
                    node.parent = None if aid == ROOT else ROOT
                else:
                    node.parent = SPINE
                current_group = aid
            else:
                if current_group is None or not current_group.startswith("sec-"):
                    problems.append(f"line {lineno}: decision '{aid}' is not inside a sec-* section")
                node.parent = current_group
            nodes[aid] = node
            order.append(aid)
            current = node
            i = j + 1
            continue
        # A plain ## heading with no anchor ends the current node's block.
        h = HEADING.match(raw)
        if h and len(h.group(1)) == 2:
            current = None
            current_group = None
            i += 1
            continue
        if current is not None:
            current.body.append(raw)
            s = SHAPES.match(raw.strip())
            b = BLOCKED_BY.match(raw.strip())
            t = TOUCHES.match(raw.strip())
            c = CHANGES.search(raw)
            if t:
                found = [{"file": f, "id": a, "label": lab} for lab, f, a in FILE_LINK.findall(t.group(1))]
                if not found:
                    problems.append(f"line {lineno}: Touches plan line of '{current.id}' has no [text](FILE.md#id) link")
                current.touches.extend(found)
            elif b:
                targets = [t for _, t in LINK.findall(b.group(1))]
                if not targets:
                    problems.append(f"line {lineno}: Blocked by line of '{current.id}' has no links")
                current.blocked_by.extend(targets)
            elif s:
                current.shapes_lines += 1
                rest = s.group(1).strip()
                targets = [t for _, t in LINK.findall(rest)]
                if not targets and rest != "none":
                    problems.append(f"line {lineno}: Shapes line of '{current.id}' has no links and is not 'none'")
                current.shapes.extend(targets)
            elif c:
                opt = OPTION.search(raw)
                label = opt.group(1).strip() if opt else None
                if label is None:
                    problems.append(f"line {lineno}: '→ changes' line in '{current.id}' names no **option**")
                targets = [t for _, t in LINK.findall(c.group(1))]
                current.changes.append({"option": label, "targets": targets, "line": lineno})
                before = raw[: c.start()]
                current.mentions.extend(t for _, t in LINK.findall(before))
            else:
                current.mentions.extend(t for _, t in LINK.findall(raw))
        i += 1

    # A file with no 4/4 hangs its sections straight off the whole picture.
    if SPINE not in nodes:
        for n in nodes.values():
            if n.parent == SPINE:
                n.parent = ROOT if ROOT in nodes else None
    return {"nodes": nodes, "order": order, "anchors": anchors, "links": links, "problems": problems}


def anchors_of(path: Path) -> set[str]:
    return {m.group(1) for m in (ANCHOR.match(ln) for ln in path.read_text(encoding="utf-8").splitlines()) if m}


def touch_problems(nodes: dict[str, Node], base: Path) -> list[str]:
    """Every `Touches plan` link must name a file beside this one and an anchor that file holds."""
    problems: list[str] = []
    seen: dict[str, set[str] | None] = {}
    for n in nodes.values():
        for t in n.touches:
            f = t["file"]
            if f not in seen:
                p = base / f
                seen[f] = anchors_of(p) if p.is_file() else None
            if seen[f] is None:
                problems.append(f"'{n.id}' touches {f}#{t['id']}, but {f} is not beside this file")
            elif t["id"] not in seen[f]:
                problems.append(f"'{n.id}' touches {f}#{t['id']}, which has no anchor there")
    return problems


BRIEF_FIELD = re.compile(r"^- \*\*(.+?)\*\*\s*(.*)$")
# An option's plain-language line: `*Means:*` under its option, or one that names it,
# `*Costs (a, Rec):*`. The three kinds are what DL-471 item 1 asks of every option.
EXPLAIN = re.compile(r"^(\s*)- \*(Means|Costs|Opens or blocks)(?: \(([^)]*)\))?:\*\s*(.*)$")
EXPLAIN_KEY = {"Means": "means", "Costs": "costs", "Opens or blocks": "opens"}
BRIEF_WHY = re.compile(r"^\s*- \*Why:\*\s*(.*)$")
# Kept for server.py: the Rec block leaves these lines to `why` and the option cards.
BRIEF_MEANS_NAMED = re.compile(r"^\s*- \*(?:Means|Costs|Opens or blocks) \(([^)]+)\):\*\s*(.*)$")
LETTER_BULLET = re.compile(r"^(\s*)- \*\*([^*]+)\*\*\s*(.*)$")
# An option named by an italic line of its own, its Means/Costs/Opens nested under it.
HEADER_OPTION = re.compile(r"^(\s*)- \*([^*]+?):\*\s*$")
WORD = re.compile(r"^- \*([^*]+?)\*:?\s*(.*)$")
NUMBERED = re.compile(r"^(\d+)\. (.*)$")
BOLD_PARA = re.compile(r"^\*\*([^*]+)\*\*\s*$")
CHANGES_TAIL = re.compile(r"\s*→ changes .*$")
SUB_OPTION = re.compile(r"^\*\*([^*]+)\*\*\s*(.*)$")
INLINE_BOLD = re.compile(r"\*\*([^*]+)\*\*\s*(.*?)(?=\s*·\s*\*\*[^*]+\*\*|$)")
PLAIN_OPTION = re.compile(r"^([a-z]\d)\s+(.*)$")
SHORT_ID = re.compile(r"^(?:[A-Za-z]\d?|\d{1,2})$")
# What /api/choose accepts as an option label.
CHOICE_LABEL = re.compile(r"^[A-Za-z0-9][A-Za-z0-9 .\-]{0,60}$")
REC_SUFFIX = re.compile(r"\s*\((?:Rec|rec)\)\s*$")
# `Rec (all three):` — who agrees, not what is recommended.
LEAD_PAREN = re.compile(r"^\s*\([^)]*\)\s*:?\s*")
PAREN = re.compile(r"\([^)]*\)")
HEAD_SPLIT = re.compile(r"\s*(?:\+|,|;|&|/|\band\b)\s*")
HEAD_WORD = re.compile(r"^[\"'“]?([A-Za-z0-9][A-Za-z0-9-]{0,11})[\"'”]?(?=$|[\s.,;:!)])")
# The Rec names an option by number or letter: "option 1", "option A".
OPTION_WORD = re.compile(r"(?<!\bnot )(?<!\bno )\boption\s+([A-Za-z0-9]{1,3})\b", re.IGNORECASE)
YES_TO = re.compile(r"\byes to ([A-Za-z0-9]{1,3})\b", re.IGNORECASE)
# A letter that opens the Rec's words, as in "a now, b later" — never "a probe".
REST_LETTER = re.compile(
    r"^\**([A-Za-z0-9]{1,3})\**(?=[.,;:)]|\s+(?:now|later|first|then|plus|\+|and|with|for)\b)"
)
NO_REC = re.compile(r"\bno rec\b", re.IGNORECASE)
# Words that only continue a sentence the reader has not seen.
CONTINUES = {
    "that", "this", "these", "those", "which", "same", "above", "below",
    "and", "or", "but", "so", "then", "plus", "also", "adjusted", "as", "with",
}
TOPIC_WORD = re.compile(r"^[a-z][\w-]*:\s")
SENTENCE_END = re.compile(r"(?<!\be\.g)(?<!\bi\.e)(?<!\bvs)[.;]\s")
TAGS = {"rec": "Rec", "your answer": "Your answer"}


def inline_options(rest: str) -> list[dict]:
    """`**a** text · **b** text` on the Options line itself."""
    out: list[dict] = []
    if not rest:
        return out
    if INLINE_BOLD.search(rest):
        # Split at each bold label, so a ` · ` inside one option's words stays in it.
        for m in INLINE_BOLD.finditer(rest):
            text = m.group(2).strip()
            text = text[:-1] if text.endswith(".") and not text.endswith("..") else text
            out.append(new_option(m.group(1).strip(), text))
        return out
    for part in [p.strip() for p in rest.split(" · ") if p.strip()]:
        part = part.rstrip(".") if part.endswith(".") and not part.endswith("..") else part
        m = SUB_OPTION.match(part)
        if m:
            out.append(new_option(m.group(1).strip(), m.group(2).strip()))
            continue
        pieces = re.split(r"\s/\s(?=[a-z]\d\s)", part)
        if PLAIN_OPTION.match(pieces[0]):
            for piece in pieces:
                pm = PLAIN_OPTION.match(piece)
                out.append(new_option(pm.group(1), pm.group(2).strip()) if pm else new_option(None, piece))
            continue
        out.append(new_option(None, part))
    return out


def rec_head(label: str) -> str:
    """What the bold Rec label says after "Rec": `Rec (all three): A, LATER.` -> `(all three): A, LATER.`"""
    label = label.strip().rstrip(":").strip()
    return label[3:].lstrip(" :,;").strip() if label.lower().startswith("rec") else label


def plain(text: str) -> str:
    return text.replace("**", "").replace("`", "").strip()


def rec_names(head: str, rest: str, why: str | None) -> list[str]:
    """Every word the Rec uses that could be an option's label, in order.

    Read from the bold head (`1b + 2a`, `A, for the 07:00 watch only`), from a
    letter opening the Rec's words (`a now, b later`), and from "option 1" or
    "yes to c". The Why counts only when the Rec line names nothing. Words that
    are no option's label are dropped by the caller, so "merge" in "b now, merge
    the stores" costs nothing.
    """
    names: list[str] = []

    def add(word: str) -> None:
        if word and word not in names:
            names.append(word)

    words = plain(rest)
    cut = NO_REC.search(words)
    if cut:
        words = words[: cut.start()]
    h = plain(LEAD_PAREN.sub("", head))
    h_cut = NO_REC.search(h)
    if h_cut:
        h = h[: h_cut.start()]
    for part in HEAD_SPLIT.split(PAREN.sub("", h)):
        m = HEAD_WORD.match(part.strip())
        if m:
            add(m.group(1))
    if not names:
        m = REST_LETTER.match(words.lstrip(" ,;:"))
        if m:
            add(m.group(1))
    for text in (h, words):
        for m in OPTION_WORD.finditer(text):
            add(m.group(1))
        for m in YES_TO.finditer(text):
            add(m.group(1))
    if not names and why:
        for m in OPTION_WORD.finditer(plain(why)):
            add(m.group(1))
    return names


def is_topic_list(text: str) -> bool:
    """"Clash C6, clash C7, memory-file delete": names of things, not a recommendation."""
    parts = [p for p in re.split(r"\s*[;,·]\s*", plain(text).rstrip(".")) if p]
    return len(parts) >= 2 and all(len(p.split()) <= 3 for p in parts)


def rec_problem(head: str, rest: str) -> str | None:
    """Why the Rec line cannot stand alone in the box, or None when it can.

    A reader who has not seen the lines above must be able to act on it: it
    may not open mid-sentence ("that. S once F1 lands."), be only a lead-in to
    a list, open with a topic word ("interactive: …"), or be a list of topics.
    """
    h = plain(LEAD_PAREN.sub("", head)).rstrip(":").strip()
    body = plain(rest).lstrip(" ,.;:").strip()
    if not h:
        if not body:
            return "the Rec line is only a lead-in"
        first = re.split(r"[\s.,;:]", body, 1)[0].lower()
        if first in CONTINUES:
            return f"the Rec line starts mid-sentence (\"{first}\")"
        if TOPIC_WORD.match(body):
            return "the Rec line starts with a topic word"
        if body.endswith(":"):
            return "the Rec line is only a lead-in"
        if is_topic_list(body):
            return "the Rec line is a list of topics"
        return None
    if not body:
        return "the Rec line only names the option"
    if body.endswith(":"):
        return "the Rec line ends as a lead-in"
    return None


def new_option(label: str | None, text: str) -> dict:
    return {"label": label, "text": CHANGES_TAIL.sub("", text).strip(), "means": None, "costs": None, "opens": None, "tags": []}


def short_label(text: str) -> str:
    """The option's first clause, for its card: one short line; the full text stays in `text`."""
    t = text.strip()
    m = SENTENCE_END.search(t)
    if m and m.start() > 0:
        t = t[: m.start()]
    if len(t) > 60:
        i = t.find(", ", 12)
        if i > 0:
            t = t[:i]
    if len(t) > 70:
        t = t[:69].rsplit(" ", 1)[0] + "…"
    return t


def named_parts(label: str) -> tuple[str | None, str, list[str]]:
    """`a, YOUR ANSWER` -> ('a', '', ['Your answer']); `keep three rings, Rec` -> (None, 'keep three rings', ['Rec'])."""
    parts = [p.strip() for p in label.split(",") if p.strip()]
    tags = [TAGS[p.lower()] for p in parts if p.lower() in TAGS]
    rest = [p for p in parts if p.lower() not in TAGS]
    if rest and SHORT_ID.match(rest[0]):
        return rest[0], ", ".join(rest[1:]), tags
    return None, ", ".join(rest), tags


def find_option(opts: list[dict], letter: str | None, text: str, tags: list[str], exact: bool = False) -> dict | None:
    """The option a named line means: by letter, by its words, or `(rec)` by the Rec tag.

    `exact` stops before the prefix match, which can only guess.
    """
    if letter is not None:
        return next((o for o in opts if o["label"] is not None and o["label"].lower() == letter.lower()), None)
    t = text.lower()
    if not t:
        # `(rec)` alone: the option the file tags as the Rec.
        return next((o for o in opts if any(g in o["tags"] for g in tags)), None) if tags else None
    same = next((o for o in opts if o["text"].lower() == t or (o["label"] or "").lower() == t), None)
    if same is not None or exact:
        return same
    return next((o for o in opts if o["text"] and (o["text"].lower().startswith(t) or t.startswith(o["text"].lower()))), None)


def add_tags(o: dict, tags: list[str]) -> None:
    for g in tags:
        if g not in o["tags"]:
            o["tags"].append(g)


def brief_fields(lines: list[str], options_too: bool = True) -> dict:
    """The plain-language fields of one block whose fields sit at column 0.

    `inShort`, `missing` and `answerSoFar` are Markdown lines (the field's first
    line, then its sub-bullets). `words` is the Words used glossary. `options` is
    every option the block explains, in file order, each with its Means, Costs
    and Opens or blocks. `why` is the Rec's Why. Each field counts once, at its
    first appearance. Anything the file lacks is empty, never filled in.
    """
    out: dict = {
        "inShort": [], "words": [], "why": None, "answerSoFar": [], "missing": [], "options": [], "rec": [],
        "recLine": None,
    }
    opts: list[dict] = out["options"]
    seen: set[str] = set()
    field: str | None = None
    current: tuple[dict, int] | None = None
    header: tuple[str, list[str], int] | None = None
    last_means: dict | None = None
    words: list[dict] = out["words"]
    for raw in lines:
        f = BRIEF_FIELD.match(raw)
        if f:
            name = f.group(1).strip().rstrip(":").strip().lower()
            rest = f.group(2).strip()
            current = None
            header = None
            if name.startswith("rec") and "rec" not in seen:
                seen.add("rec")
                out["recLine"] = (rec_head(f.group(1)), rest)
                field = "rec"
                continue
            if name in seen:
                field = None
                continue
            seen.add(name)
            field = name
            if name == "in short" and rest:
                out["inShort"].append(rest)
            elif name == "missing to decide" and rest:
                out["missing"].append(rest)
            elif name == "your answer so far" and rest:
                out["answerSoFar"].append(rest)
            elif name == "why" and rest and out["why"] is None:
                out["why"] = rest
            elif name.startswith("options") and options_too:
                opts.extend(inline_options(rest))
            continue
        if not raw.strip():
            continue
        if options_too:
            e = EXPLAIN.match(raw)
            if e:
                indent, kind, label, text = len(e.group(1)), EXPLAIN_KEY[e.group(2)], e.group(3), e.group(4).strip()
                target = None
                if label is not None:
                    letter, otext, tags = named_parts(label)
                    target = find_option(opts, letter, otext, tags, exact=True)
                    # The file writes Means, Costs, Opens or blocks in a run and often
                    # shortens the later labels ("(size on open)"): those go with the
                    # option the run's Means named.
                    if target is None and kind != "means" and last_means is not None and last_means[kind] is None:
                        target = last_means
                    if target is None:
                        target = find_option(opts, letter, otext, tags)
                    if target is None:
                        target = new_option(letter, otext)
                        opts.append(target)
                    add_tags(target, tags)
                    if kind == "means":
                        last_means = target
                elif current is not None and indent > current[1]:
                    target = current[0]
                elif header is not None and indent > header[2]:
                    target = find_option(opts, None, header[0], [])
                    if target is None:
                        target = new_option(None, header[0])
                        opts.append(target)
                    add_tags(target, header[1])
                    current = (target, header[2])
                    header = None
                if target is not None and target[kind] is None:
                    target[kind] = text
                continue
            w = BRIEF_WHY.match(raw)
            if w:
                # The Rec's reason, wherever the file puts it (under Rec, or under a clash).
                if out["why"] is None:
                    out["why"] = w.group(1).strip()
                continue
        if field is None:
            continue
        if not raw.startswith("  "):
            field = None
            current = None
            header = None
            continue
        sub = raw[2:]
        if field == "in short":
            out["inShort"].append(sub)
        elif field == "missing to decide":
            out["missing"].append(sub)
        elif field == "your answer so far":
            out["answerSoFar"].append(sub)
        elif field == "words used":
            w = WORD.match(sub)
            if w:
                words.append({"term": w.group(1).strip().rstrip(":"), "text": w.group(2).strip()})
            elif words and sub.startswith("  "):
                words[-1]["text"] += " " + sub.strip().lstrip("- ")
        elif field == "why":
            if out["why"] is not None:
                out["why"] += " " + sub.strip().lstrip("- ")
        elif field == "rec" or field.startswith("options"):
            if not options_too:
                continue
            lb = LETTER_BULLET.match(raw)
            if lb and field.startswith("options"):
                label, text = lb.group(2).strip(), lb.group(3)
                o = next((x for x in opts if x["label"] == label), None)
                if o is None:
                    # An unlabelled inline option the sub-bullet names by its own words.
                    o = next((x for x in opts if x["label"] is None and label in x["text"]), None)
                    if o is not None:
                        o["label"] = label
                if o is None:
                    o = new_option(label, text)
                    opts.append(o)
                elif text and not o["text"]:
                    o["text"] = CHANGES_TAIL.sub("", text).strip()
                current = (o, len(lb.group(1)))
                header = None
                continue
            h = HEADER_OPTION.match(raw)
            if h:
                name = h.group(2).strip()
                tags = ["Rec"] if REC_SUFFIX.search(name) else []
                header = (REC_SUFFIX.sub("", name).strip(), tags, len(h.group(1)))
                current = None
    return out


def finish_options(opts: list[dict], rec: list[str]) -> tuple[list[dict], list[str]]:
    """Labels every option once: its letter, a short plain name, else the next free number.

    When the file explains its options by name, an unlettered phrase on the
    Options line that no explanation names is the same choice in other words;
    it is left out of the cards and returned, so the box can say so.
    """
    left_out: list[str] = []
    if any(o["means"] or o["costs"] or o["opens"] for o in opts):
        keep = []
        for o in opts:
            if o["label"] is None and not (o["means"] or o["costs"] or o["opens"]):
                left_out.append(o["text"])
            else:
                keep.append(o)
        opts = keep
    for o in opts:
        o["text"] = CHANGES_TAIL.sub("", o["text"]).strip()
        o["numbered"] = False
        if o["label"] is None and o["text"] and len(o["text"]) <= 24 and CHOICE_LABEL.match(o["text"]):
            o["label"] = o["text"]
    used = {o["label"] for o in opts if o["label"] is not None}
    n = 0
    for o in opts:
        if o["label"] is None:
            n += 1
            while str(n) in used:
                n += 1
            o["label"] = str(n)
            o["numbered"] = True
            used.add(o["label"])
    # After numbering, so "option 1" finds a card the view numbered.
    for r in rec:
        hit = next((o for o in opts if o["label"] == r), None)
        if hit is None:
            hit = next((o for o in opts if o["label"].lower() == r.lower()), None)
        if hit is not None:
            add_tags(hit, ["Rec"])
    for o in opts:
        o["short"] = short_label(o["text"]) if o["text"] else ""
    return opts, left_out


def context_items(body: list[str]) -> list[dict]:
    """A read-first page's numbered items (and bold-headed blocks), each with its own plain fields."""
    items: list[dict] = []
    group: str | None = None
    cur: dict | None = None
    indent = 0
    for raw in body:
        if not raw.strip():
            continue
        m = NUMBERED.match(raw)
        if m:
            cur = {"title": m.group(2).strip(), "group": group, "lines": []}
            indent = len(m.group(1)) + 2
            items.append(cur)
            continue
        b = BOLD_PARA.match(raw)
        if b:
            group = b.group(1).strip().rstrip(":")
            # A bold-headed block whose fields sit at column 0 is an item of its own.
            cur = {"title": group, "group": group, "lines": [], "bare": True}
            indent = 0
            items.append(cur)
            continue
        if cur is None:
            continue
        if cur.get("bare"):
            if BRIEF_FIELD.match(raw) or raw.startswith("  "):
                cur["lines"].append(raw)
            else:
                cur = None
            continue
        if raw.startswith(" " * indent):
            cur["lines"].append(raw[indent:])
        else:
            cur = None
    out = []
    for it in items:
        f = brief_fields(it["lines"], options_too=False)
        if f["inShort"] or f["words"] or f["why"] or f["answerSoFar"] or f["missing"]:
            out.append({
                "title": it["title"], "group": it["group"], "inShort": f["inShort"], "words": f["words"],
                "why": f["why"], "answerSoFar": f["answerSoFar"], "missing": f["missing"],
            })
    return out


def brief(body: list[str], context: bool = False) -> dict:
    """What a reader needs to decide (DL-471 item 1), read from the plain-language lines.

    A read-first page is never a choice: it has no options, and its numbered
    items carry their own fields in `items`.
    """
    if context:
        lead = []
        for raw in body:
            if NUMBERED.match(raw) or BOLD_PARA.match(raw):
                break
            lead.append(raw)
        out = brief_fields(lead, options_too=False)
        out["options"] = []
        out["optionsLeftOut"] = []
        out["items"] = context_items(body)
        return out
    out = brief_fields(body)
    if out["recLine"] is not None:
        out["rec"] = rec_names(out["recLine"][0], out["recLine"][1], out["why"])
    out["options"], out["optionsLeftOut"] = finish_options(out["options"], out["rec"])
    out["items"] = []
    return out


def find_cycles(nodes: dict[str, Node]) -> list[list[str]]:
    WHITE, GREY, BLACK = 0, 1, 2
    colour = {n: WHITE for n in nodes}
    stack: list[str] = []
    cycles: list[list[str]] = []

    def visit(n: str) -> None:
        colour[n] = GREY
        stack.append(n)
        for t in nodes[n].shapes:
            if t not in nodes:
                continue
            if colour[t] == GREY:
                cycles.append(stack[stack.index(t):] + [t])
            elif colour[t] == WHITE:
                visit(t)
        stack.pop()
        colour[n] = BLACK

    for n in nodes:
        if colour[n] == WHITE:
            visit(n)
    return cycles


def map_answer_first(text: str) -> list[tuple[str, str]]:
    """(up, down) pairs from the Map's last column: a decision listed there shapes the row's decision."""
    pairs: list[tuple[str, str]] = []
    in_map = False
    for raw in text.splitlines():
        if raw.strip() == '<a id="map"></a>':
            in_map = True
            continue
        if in_map and raw.strip() == "---":
            break
        if in_map and raw.startswith("| ["):
            cells = [c.strip() for c in raw.strip().strip("|").split("|")]
            row = LINK.findall(cells[0])
            if not row:
                continue
            down = row[0][1]
            for _, up in LINK.findall(cells[-1]):
                pairs.append((up, down))
    return pairs


def check(parsed: dict, text: str | None = None, base: Path | None = None) -> dict:
    """`base` is the md's folder: with it, every Touches plan link is checked against its file."""
    nodes: dict[str, Node] = parsed["nodes"]
    anchors = parsed["anchors"]
    problems = list(parsed["problems"])
    if base is not None:
        problems.extend(touch_problems(nodes, base))
    elif any(n.touches for n in nodes.values()):
        problems.append("the file has Touches plan links, but the check was given no folder to resolve them in")
    map_pairs = map_answer_first(text) if text is not None else []
    for up, down in map_pairs:
        if up in nodes and down not in nodes[up].shapes:
            problems.append(f"Map says answer {up} before {down}, but {up} does not Shape {down}")

    for lineno, target in parsed["links"]:
        if target not in anchors:
            problems.append(f"line {lineno}: link '#{target}' has no anchor")

    for n in nodes.values():
        if n.kind == "decision" and n.shapes_lines != 1:
            problems.append(f"decision '{n.id}' has {n.shapes_lines} Shapes lines, expected 1")
        for t in n.shapes:
            if t not in nodes:
                problems.append(f"'{n.id}' Shapes '{t}', which is not a tree node")
            if t == n.id:
                problems.append(f"'{n.id}' Shapes itself")
        for ch in n.changes:
            for t in ch["targets"]:
                if t not in nodes:
                    problems.append(f"line {ch['line']}: '{n.id}' option {ch['option']} changes '{t}', not a tree node")
        for t in n.blocked_by:
            if t not in nodes:
                problems.append(f"'{n.id}' is blocked by '{t}', which is not a tree node")
            if t == n.id:
                problems.append(f"'{n.id}' is blocked by itself")

    cycles = find_cycles(nodes)
    for c in cycles:
        problems.append("Shapes cycle: " + " -> ".join(c))

    shapes_edges = sum(len(n.shapes) for n in nodes.values())
    changes_edges = sum(len(ch["targets"]) for n in nodes.values() for ch in n.changes)
    mention_edges = sum(len({t for t in n.mentions if t != n.id and t in nodes}) for n in nodes.values())
    contains_edges = sum(1 for n in nodes.values() if n.parent is not None)
    counts = {
        "nodes": len(nodes),
        "context": sum(1 for n in nodes.values() if n.kind == "context"),
        "groups": sum(1 for n in nodes.values() if n.kind == "group"),
        "decisions": sum(1 for n in nodes.values() if n.kind == "decision"),
        "contains": contains_edges,
        "shapes": shapes_edges,
        "blocked_by": sum(len(n.blocked_by) for n in nodes.values()),
        "touches": sum(len(n.touches) for n in nodes.values()),
        "changes": changes_edges,
        "changes_lines": sum(len(n.changes) for n in nodes.values()),
        "mentions": mention_edges,
        "links_checked": len(parsed["links"]),
        "anchors": len(anchors),
        "decisions_shaping_nothing": sum(1 for n in nodes.values() if n.kind == "decision" and not n.shapes),
        # Every decision says what waits on its answer (DL-471): a box without it cannot be weighed.
        "decisions_without_unblocks": sum(
            1 for n in nodes.values() if n.kind == "decision" and not any(UNBLOCKS_LINE.match(ln) for ln in n.body)
        ),
        "map_answer_first_pairs": len(map_pairs),
        "shapes_between_decisions": sum(
            1 for n in nodes.values() if n.kind == "decision" for t in n.shapes
        ),
    }
    return {"ok": not problems, "counts": counts, "problems": problems, "cycles": cycles}


def to_json(parsed: dict) -> dict:
    out = []
    for nid in parsed["order"]:
        n = parsed["nodes"][nid]
        out.append({
            "id": n.id, "kind": n.kind, "title": n.title, "line": n.line, "parent": n.parent,
            "shapes": n.shapes, "blocked_by": n.blocked_by, "touches": n.touches, "changes": n.changes,
            "mentions": sorted({t for t in n.mentions if t != n.id and t in parsed["nodes"]}),
        })
    return {"nodes": out}


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__)
        return 2
    with open(argv[1], encoding="utf-8") as fh:
        text = fh.read()
    parsed = parse(text)
    result = check(parsed, text, Path(argv[1]).resolve().parent)
    if "--json" in argv:
        print(json.dumps({**to_json(parsed), **result}, indent=1, ensure_ascii=False))
    else:
        for k, v in result["counts"].items():
            print(f"{k}: {v}")
        for p in result["problems"]:
            print("PROBLEM:", p)
        print("RESULT:", "PASS" if result["ok"] else "FAIL")
    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
