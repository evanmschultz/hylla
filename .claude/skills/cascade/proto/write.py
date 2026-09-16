"""The ONLY write path the board has: a comment, landed through node.py.

node.py is field-level authority over a record, and nothing here reimplements any part of it —
this module decides nothing about the record and only carries an author's bytes to the one writer
allowed to store them.

THE BODY GOES ON STDIN. An argv value passes through a shell where an unescaped backtick is command
substitution, which is why node.py refuses one; a temporary file escapes that but makes the board
mint a file per comment, and node.py refuses a scratch path because a body whose only copy was
session-local can never be compared against what landed. A pipe has neither problem.
"""
from __future__ import annotations

import datetime
import pathlib
import subprocess

NODE_PY = pathlib.Path(__file__).resolve().parent.parent / "node.py"
TS_FORMAT = "%Y-%m-%dT%H:%M:%SZ"


def _now() -> str:
    return datetime.datetime.now(datetime.UTC).strftime(TS_FORMAT)


def comment(cascades_root: str, cascade: str, nid: str, body: str, author: str,
            receiver: str | None = None, escalate: bool = False,
            ts: str = "") -> tuple[bool, str]:
    """Append a comment to one record. Returns (ok, message).

    An empty or whitespace body is refused BEFORE node.py is reached: a comment carrying nothing is
    an author's failed run, and appending it writes a graded-looking entry that says nothing.
    """
    if not body or not body.strip():
        return False, ("REFUSED: an empty body appends a comment that says nothing; "
                       "nothing was written")
    if not author or not author.strip():
        return False, "REFUSED: a comment needs an author"
    cmd = ["python3", "-B", str(NODE_PY), "comment",
           str(pathlib.Path(cascades_root) / cascade),
           "--id", nid, "--author", author, "--ts", ts or _now(), "--body-stdin"]
    if receiver:
        cmd += ["--receiver", receiver]
    if escalate:
        cmd.append("--escalate")
    proc = subprocess.run(cmd, input=body, capture_output=True, text=True)
    if proc.returncode != 0:
        # node.py's own wording, verbatim: a refusal restated here is a second rule nobody can
        # find in the writer that actually enforced it.
        return False, (proc.stderr or proc.stdout).strip()
    return True, proc.stdout.strip()
