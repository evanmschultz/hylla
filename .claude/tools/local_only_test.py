"""No file the repository carries names this machine's setup (DL-569).

The developer's window manager, his home folder and his build volume live in untracked local files
(`.hylla/`, `.claude/settings.local.json`) and in declarations the tooling reads (the scratch root,
`$HOME`, `$PARK_TEST_WINDOW_HOOK`). A tracked file that names one makes the tooling rely on this
machine, or tells a reader that it does.

Scanned: every file git tracks, plus every untracked file it does not ignore, so a lane's new file
is caught before it is committed. Exempt: the decisions log, which records rulings in the words they
were given; `docs/evidence/`, which is captured output; and the recorded fixtures named in EXEMPT,
each with its reason. An exemption that no longer matches anything is stale and fails, so the list
can only shrink.

The forbidden words are assembled from parts, so this file needs no exemption of its own.

    python3 -B .claude/tools/local_only_test.py
"""

import os
import subprocess
import sys
import tempfile

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

# (what it is, the bytes, whether letter case is ignored)
FORBIDDEN = (
    ("the developer's window manager", ("aero" + "space").encode(), True),
    ("the developer's build volume", ("/Volumes/" + "HyllaBuild").encode(), False),
    ("the developer's home folder", ("/Users/" + "evanschultz").encode(), False),
)
EXEMPT_PREFIXES = {
    "docs/MVP_DECISIONS_LOG.md": "records rulings in the words they were given",
    "docs/evidence/": "captured output, kept as it was captured",
}
EXEMPT = {
    "crates/hylla-findings/tests/fixtures/osv_scanner_real.sarif.json":
        "a real osv-scanner SARIF, captured with its absolute file URIs",
    "crates/hylla-findings/fuzz/corpus/sarif_parse/osv_scanner_real.json":
        "the same capture, seeding the SARIF fuzz corpus",
    "crates/hylla-harness/tests/fixtures/claude_stream_json_hi.jsonl":
        "a real Claude Code stream-json transcript, captured with its cwd",
    "crates/hylla-checks/src/sarif_ingest.rs":
        "OWED: a test literal in the shape of the osv-scanner capture; replace it in a Rust lane",
}


def exempt(path):
    return path in EXEMPT or any(path.startswith(p) for p in EXEMPT_PREFIXES)


def files(repo):
    """Every path git tracks or would track, relative to `repo`. A git failure raises: a listing
    that cannot be read must never read as "nothing to scan"."""
    p = subprocess.run(["git", "-C", repo, "ls-files", "-z", "--cached", "--others",
                        "--exclude-standard"], capture_output=True)
    if p.returncode:
        raise RuntimeError(f"git ls-files: {p.stderr.decode(errors='replace').strip()}")
    paths = sorted({f for f in p.stdout.decode().split("\0") if f})
    if not paths:
        raise RuntimeError("git ls-files listed nothing")
    return paths


def hits(repo, paths):
    """{path: [what it names]} for every path that names this machine's setup. A path git lists
    but the tree lacks, such as a deletion not yet committed, is skipped."""
    found = {}
    for path in paths:
        full = os.path.join(repo, path)
        if not os.path.isfile(full) or os.path.islink(full):
            continue
        with open(full, "rb") as fh:
            data = fh.read()
        lower = data.lower()
        named = [what for what, word, fold in FORBIDDEN
                 if (word.lower() in lower if fold else word in data)]
        if named:
            found[path] = named
    return found


def main():
    bad = []
    found = hits(REPO, files(REPO))
    for path, named in sorted(found.items()):
        if not exempt(path):
            bad.append(f"{path} names {', '.join(named)}: declare it locally instead (DL-569)")
    for path in sorted(EXEMPT):
        if path not in found:
            bad.append(f"EXEMPT names {path}, which no longer names this machine's setup or is "
                       "gone: remove the stale exemption")
    for prefix in sorted(EXEMPT_PREFIXES):
        if not any(p.startswith(prefix) for p in found):
            bad.append(f"EXEMPT_PREFIXES names {prefix}, under which nothing names this "
                       "machine's setup: remove the stale exemption")

    # Positive control: the scanner reads a file that names each word, in any case where
    # case is ignored, and passes one that names none.
    with tempfile.TemporaryDirectory(prefix="local-only-test-") as box:
        samples = {f"s{i}.txt": (word.upper() if fold else word) for i, (_, word, fold)
                   in enumerate(FORBIDDEN)}
        samples["clean.txt"] = b"$HOME/.cargo/bin and the declared scratch root"
        for name, body in samples.items():
            with open(os.path.join(box, name), "wb") as fh:
                fh.write(b"before " + body + b" after\n")
        seen = hits(box, sorted(samples))
        if sorted(seen) != sorted(n for n in samples if n != "clean.txt"):
            bad.append(f"control: the scanner saw {sorted(seen)} of {sorted(samples)}")

    print(f"scanned {len(files(REPO))} files; {len(found)} name this machine's setup, "
          f"{sum(1 for p in found if exempt(p))} of them exempt")
    for line in bad:
        print(f"FAIL  {line}")
    print("RESULT: " + ("FAIL" if bad else "PASS"))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
