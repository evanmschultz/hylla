"""Tests for isolated mutation copies.

    python3 -B .claude/skills/cascade/copies_test.py
"""
import os
import pathlib
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import copies  # noqa: E402

checks = []

with tempfile.TemporaryDirectory() as t:
    base = os.path.join(t, "tmp")
    os.mkdir(base)
    src = pathlib.Path(t) / "repo"
    (src / "crates" / "a" / "src").mkdir(parents=True)
    (src / "crates" / "a" / "src" / "lib.rs").write_text("fn a() {}\n")
    (src / ".git").write_text("gitdir: /somewhere/worktrees/main\n")
    (src / "target" / "debug").mkdir(parents=True)
    (src / "graphify-out").mkdir()
    (src / "app").mkdir()
    (src / "app" / "x.ts").write_text("export {}\n")

    c = copies.make_copy("PG-A4t build-qa/falsification", src=str(src), base=base)
    cp = pathlib.Path(c)
    checks.append(("copy carries source files", (cp / "crates" / "a" / "src" / "lib.rs").read_text() == "fn a() {}\n"
                   and (cp / "app" / "x.ts").exists()))
    checks.append(("copy carries no .git, target or graphify-out",
                   not (cp / ".git").exists() and not (cp / "target").exists() and not (cp / "graphify-out").exists()))
    (cp / "crates" / "a" / "src" / "lib.rs").write_text("MUTATED\n")
    checks.append(("mutating the copy leaves the source untouched",
                   (src / "crates" / "a" / "src" / "lib.rs").read_text() == "fn a() {}\n"))
    checks.append(("copy name is safe and prefixed", cp.name.startswith(copies.PREFIX) and "/" not in cp.name[len(copies.PREFIX):]))

    refused = False
    try:
        copies.remove_copy(str(src), base=base)
    except ValueError:
        refused = True
    checks.append(("remove refuses a path it did not mint", refused and (src / "crates").exists()))

    checks.append(("remove deletes the copy", copies.remove_copy(c, base=base) and not cp.exists()))

    stale = copies.make_copy("stale", src=str(src), base=base)
    keep = pathlib.Path(base) / "unrelated-dir"
    keep.mkdir()
    swept = copies.sweep(base=base)
    checks.append(("sweep removes leftover copies and nothing else",
                   swept == [stale] and not os.path.exists(stale) and keep.exists()))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
