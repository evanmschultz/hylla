"""Tests for isolated mutation copies.

    python3 -B .claude/skills/cascade/copies_test.py
"""
import os
import pathlib
import sys
import tempfile
import time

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

# SLOTS: one fixed path per concurrent job, resynced so no file is older than an artifact built from
# different bytes, and deleted on close.
with tempfile.TemporaryDirectory() as t:
    base = os.path.join(t, "tmp")
    os.mkdir(base)
    src = pathlib.Path(t) / "repo"
    lib = src / "crates" / "a" / "src" / "lib.rs"
    lib.parent.mkdir(parents=True)
    lib.write_text("fn a() {}\n")
    (src / "keep.txt").write_text("k\n")
    (src / "gone.txt").write_text("g\n")
    (src / ".git").write_text("gitdir: x\n")
    os.symlink("keep.txt", src / "link")
    old = time.time() - 10_000
    for p in (lib, src / "keep.txt", src / "gone.txt"):
        os.utime(p, (old, old))

    pool = copies.SlotPool(2, src=str(src), base=base)
    s0 = pool.acquire()
    s1 = pool.acquire()
    slot_lib = pathlib.Path(s0.path) / "crates" / "a" / "src" / "lib.rs"
    checks.append(("slots live at fixed, distinct, prefixed paths",
                   os.path.basename(s0.path) == f"{copies.SLOT_PREFIX}0" and os.path.basename(s1.path) == f"{copies.SLOT_PREFIX}1"
                   and copies.is_copy(s0.path, base=base)))
    checks.append(("a new slot carries the tree, no .git, symlinks intact",
                   slot_lib.read_text() == "fn a() {}\n" and not (pathlib.Path(s0.path) / ".git").exists()
                   and os.readlink(pathlib.Path(s0.path) / "link") == "keep.txt"))
    checks.append(("a new slot is stamped fresh, never the source's old mtime",
                   slot_lib.stat().st_mtime > old + 5_000))
    refused = False
    try:
        pool.acquire()
    except OSError:
        refused = True
    checks.append(("an exhausted pool refuses rather than minting a stray copy", refused))

    # A job mutates, "restores" with the source's OLD mtime (as `cp -p` would), and leaves trash.
    artifact_time = time.time()
    slot_lib.write_text("MUTATED\n")
    slot_lib.write_text("fn a() {}\n")
    os.utime(slot_lib, (old, old))
    (pathlib.Path(s0.path) / "trash.o").write_text("x")
    (pathlib.Path(s0.path) / "keep.txt").write_text("LEFT MUTATED\n")
    untouched = pathlib.Path(s0.path) / "gone.txt"
    untouched_sig = copies._sig(str(untouched))
    # Meanwhile the live tree changes: an edit, a deletion, a new file.
    (src / "keep.txt").write_text("k2\n")
    (src / "gone.txt").unlink()
    (src / "new.rs").write_text("new\n")
    pool.release(s0)
    again = pool.acquire()
    checks.append(("release then acquire reuses the same slot path", again.path == s0.path))
    checks.append(("a file restored with an old mtime is rewritten newer than any artifact built before",
                   slot_lib.read_text() == "fn a() {}\n" and slot_lib.stat().st_mtime >= artifact_time))
    checks.append(("a file the job left mutated is restored to live bytes",
                   (pathlib.Path(s0.path) / "keep.txt").read_text() == "k2\n"))
    checks.append(("job trash and live deletions are removed, live additions arrive",
                   not (pathlib.Path(s0.path) / "trash.o").exists() and not untouched.exists()
                   and (pathlib.Path(s0.path) / "new.rs").read_text() == "new\n"))
    del untouched_sig
    before = copies._sig(str(slot_lib))
    pool.release(again)
    pool.acquire()
    checks.append(("an unchanged file is not rewritten on resync", copies._sig(str(slot_lib)) == before))

    checks.append(("close deletes every slot and leaves nothing behind",
                   pool.close() and not [e for e in os.listdir(base) if e.startswith(copies.PREFIX)]))
    checks.append(("the source tree is untouched by every slot operation",
                   lib.read_text() == "fn a() {}\n" and (src / ".git").exists()))

# SLOT EDGES: a live change during the clone, nested caches, job-made root trash, a ctime-only restore.
with tempfile.TemporaryDirectory() as t:
    base = os.path.join(t, "tmp")
    os.mkdir(base)
    src = pathlib.Path(t) / "repo"
    (src / "a").mkdir(parents=True)
    (src / "a" / "f.rs").write_text("OLD\n")
    nested = src / "crates" / "x" / "fuzz" / "target"
    nested.mkdir(parents=True)
    (nested / "CACHEDIR.TAG").write_text("Signature: 8a477f597d28d172789f06886806bc55\n")
    (src / "vendor" / "dep" / ".git").mkdir(parents=True)
    real_clone = copies._clone_into

    def racing_clone(s, d):
        real_clone(s, d)
        (src / "a" / "f.rs").write_text("NEW-BYTES\n")
    copies._clone_into = racing_clone
    try:
        slot = copies.Slot(0, src=str(src), base=base)
        slot.ready()
    finally:
        copies._clone_into = real_clone
    sp = pathlib.Path(slot.path)
    slot.sync()
    checks.append(("a live change during the first clone is picked up by the next sync",
                   (sp / "a" / "f.rs").read_text() == "NEW-BYTES\n"))
    checks.append(("nested Cargo targets and nested .git are never cloned into a slot",
                   not (sp / "crates" / "x" / "fuzz" / "target").exists() and not (sp / "vendor" / "dep" / ".git").exists()
                   and (sp / "crates" / "x" / "fuzz").is_dir()))
    (sp / "target" / "debug").mkdir(parents=True)
    slot.sync()
    checks.append(("a target dir a job made at the slot root is removed on resync", not (sp / "target").exists()))
    f = sp / "a" / "f.rs"
    st = f.stat()
    f.write_text("MUT-BYTES\n")  # same size as NEW-BYTES
    os.utime(f, ns=(st.st_atime_ns, st.st_mtime_ns))
    slot.sync()
    checks.append(("a same-size mutation with its mtime put back is caught by ctime and restored",
                   f.read_text() == "NEW-BYTES\n"))
    # SWEEP AND LOCK: the supervisor sweeps slots only, and one supervisor holds a temp root at a time.
    manual = copies.make_copy("agent-tool-lens", src=str(src), base=base)
    os.mkdir(os.path.join(base, f"{copies.SLOT_PREFIX}7"))
    gone = copies.sweep(base=base, slots_only=True)
    checks.append(("a slots-only sweep never deletes a manual copy",
                   os.path.isdir(manual) and slot.path in gone and len(gone) == 2))
    first, second = copies.RunLock(base=base), copies.RunLock(base=base)
    got_first = first.acquire()
    got_second = second.acquire()
    first.release()
    checks.append(("a second supervisor cannot take the run lock while the first holds it",
                   got_first and not got_second and second.acquire()))
    second.release()
    copies.remove_copy(manual, base=base)

# MANUAL COPIES carry no nested caches either.
with tempfile.TemporaryDirectory() as t:
    base = os.path.join(t, "tmp")
    os.mkdir(base)
    src = pathlib.Path(t) / "repo"
    (src / "crates" / "x" / "fuzz" / "target").mkdir(parents=True)
    (src / "crates" / "x" / "fuzz" / "target" / "CACHEDIR.TAG").write_text("Signature: 8a477f597d28d172789f06886806bc55\n")
    (src / "crates" / "x" / "fuzz" / "lib.rs").write_text("x\n")
    mc = pathlib.Path(copies.make_copy("manual", src=str(src), base=base))
    checks.append(("a manual copy drops nested Cargo targets and keeps sources",
                   not (mc / "crates" / "x" / "fuzz" / "target").exists() and (mc / "crates" / "x" / "fuzz" / "lib.rs").exists()))
    before = copies.tmp_entries([t])
    (pathlib.Path(t) / "new-dir").mkdir()
    checks.append(("tmp_entries sees what appeared", copies.tmp_entries([t]) - before == {os.path.join(os.path.realpath(t), "new-dir")}))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
