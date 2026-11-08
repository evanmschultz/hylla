"""Per-job git worktrees for builders: create, remove, and recover after a crash.

A builder works on its OWN branch in its OWN worktree, never in `main/` (HYLLA §6: each unit of work
gets its own branch and worktree, merged then deleted).

WHY THESE FLAGS, each measured or documented (docs/evidence/AGENT_ISOLATION_RESEARCH_2026-09-17.md at commit 54510fe6e):
- `--no-track` from a SHA: tracking writes `.git/config`, and concurrent adds then collide on its lock.
- `--lock --reason "... pid=N"`: a concurrent `git worktree prune` cannot remove a live job's worktree,
  and recovery can tell a dead job's worktree from a live one by the PID in the reason.
- One fcntl lock around every add and remove, because `flock(1)` is absent on this machine and git's
  own locks are per file, not per operation.

NOTHING HERE DELETES A BRANCH WITH UNMERGED WORK. `remove` uses `branch -d`, which refuses unmerged
commits; recovery REPORTS leftover branches rather than force-deleting them, because an abandoned
branch and an unmerged finished one look identical from here.

`stale` finds merged-branch trash `branch -d` cannot see: squash merges leave the tip off the default
branch's history, and Claude Code's workflow tool leaves `.claude/worktrees/*` behind. Only a branch
PROVEN merged (ancestor, empty diff, or a tree / whitespace-exact net patch already on the default
branch) is ever deleted, and only with `--delete`. Its worktree goes first, never forced: uncommitted
files keep it, and so do ignored files other than build output, which `worktree remove` would delete.
A worktree holding uncommitted or untracked files is DIRTY, never MERGED, whatever its tip says: a
lane at main's tip with live edits passes every tip test.

The default branch is resolved to a SHA from `refs/heads/<base>` once: a bare name loses to a tag of
the same name in git's ref lookup, and a tag holding unmerged work would then read as merged.

Remote branches of the default remote are classified the same way against the REMOTE default
branch's tip. A branch with an open pull request is OPEN-PR, and when open-PR state cannot be read
(no `gh`, a failure, a non-GitHub remote, a possibly truncated list) every remote branch is
UNDECIDABLE. `--delete-remote` fetches with `--prune` first, through an explicit refspec so pruning
can only reach `refs/remotes/<remote>/*` whatever the fetch config says, then deletes MERGED remote
branches only, leased to the classified tip, so a push that moved it since is refused. It refuses a
remote whose push URL names a different repository than its fetch URL, and refuses each delete whose
dry-run push target, with every `insteadOf`/`pushInsteadOf` applied, is not the classified repository.
Report mode is read-only.

    python3 -B worktrees.py stale [--delete] [--delete-remote] [--repo PATH] [--base BRANCH]
                                  [--remote NAME]
    python3 -B worktrees.py recover [--remove] [--repo PATH]
    python3 -B worktrees.py unlanded [--repo PATH] [--hook session-start|stop]
    python3 -B worktrees.py lease --checkout DIR
"""

import contextlib
import fcntl
import hashlib
import json
from pathlib import Path
import shutil
import stat
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

# ONE spelling, owned by reap: the sweep decides lane ownership by this prefix, so a second copy
# here could drift and let the sweep delete a live lane's build dir.
PREFIX = reap.WORKTREE_PREFIX
BRANCH_PREFIX = "work/"
_JOB = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$")
# Stamped `lane pid=N`; lanes minted earlier carry `cascade pid=N`, and a crashed one of those must
# still be recoverable, so only the `pid=` field is matched.
LOCK_LABEL = "lane"
_PID = re.compile(r"\bpid=(\d+)")


class WorktreeError(RuntimeError):
    pass


def _git(repo, *args, check=True):
    p = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if check and p.returncode:
        raise WorktreeError(f"git {' '.join(args)}: {(p.stderr or p.stdout).strip()}")
    return p.stdout


def common_dir(repo):
    """The shared git dir every worktree of this repository points at."""
    d = _git(repo, "rev-parse", "--git-common-dir").strip()
    return os.path.realpath(d if os.path.isabs(d) else os.path.join(repo, d))


def lanes_root(repo):
    """Where job worktrees live: BESIDE every working tree, never inside one.

    A lane inside a working tree is a directory an ingest or a search of that tree would walk. With a
    bare repository (this project's layout) the lanes sit in the bare root beside `main/`; with an
    ordinary repository they sit in a sibling `<name>-lanes` directory.
    """
    common = common_dir(repo)
    if os.path.basename(common) == ".git":
        top = os.path.dirname(common)
        return os.path.join(os.path.dirname(top), os.path.basename(top) + "-lanes")
    return os.path.join(common, "lanes")


@contextlib.contextmanager
def _locked(repo):
    path = os.path.join(common_dir(repo), reap.WORKTREES_LOCK)
    with open(path, "a") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


def _check_job(job):
    if not isinstance(job, str) or not _JOB.fullmatch(job):
        raise WorktreeError(f"job name {job!r} is not a safe branch/path component")


def lock_reason(job, pid):
    """The `git worktree lock` reason `recover` reads the owner from. ONE spelling for every
    tool that mints a lane, so a lane `lanes.py` made is as recoverable as one `create` made."""
    return f"{LOCK_LABEL} pid={pid} job={job}"


def _ensure_free(repo, paths, env, tmp_root, free, sweep):
    """Below the minimum, sweep finished scratch and re-measure; refuse only if still short.

    WHY AUTOMATIC: a full disk stalls every lane until a human deletes scratch the sweep can already
    prove finished. The sweep never trims the standing dirs; that stays an explicit choice. The
    caller holds cas-worktrees.lock, so the sweep must not take it again.
    """
    need = reap.min_free_bytes(env)
    if all(free(p) >= need for p in paths):
        return
    report = (sweep or reap.sweep_all)(root=tmp_root, repo=repo, env=env,
                                       hold_worktrees_lock=False)
    failed = report.get("failed", [])
    for path, size, why in report["deleted"]:
        print(f"disk guard sweep: deleted {path} ({reap._gib(size)}): {why}", file=sys.stderr)
    for path, err in failed:
        print(f"disk guard sweep: FAILED delete {path}: {err}", file=sys.stderr)
    # Said, never a refusal: this guard decides on free space alone.
    for label, err in report.get("leftover_failed", []):
        print(f"disk guard sweep: FAILED leftover pass {label}: {err}", file=sys.stderr)
    try:
        reap.check_free(paths, env=env, root=tmp_root, free=free)
    except reap.DiskGuardError as e:
        kept = "\n".join(f"  kept {p}: {why}" for p, why in report["kept"]) or "  (nothing kept)"
        notes = "".join(f"\n  NOTE {n}" for n in report["notes"])
        fails = "".join(f"\n  FAILED delete {p}: {err}" for p, err in failed)
        fails += "".join(f"\n  FAILED leftover pass {label}: {err}"
                         for label, err in report.get("leftover_failed", []))
        raise reap.DiskGuardError(f"{e}\nstill short after an automatic sweep that deleted "
                                  f"{len(report['deleted'])} paths{notes}{fails}\n{kept}") from None


def create(repo, job, base="HEAD", pid=None, tmp_root=None, env=None, free=None, sweep=None):
    """A locked worktree at `lanes/<PREFIX><job>` on new branch `<BRANCH_PREFIX><job>`; returns its path.

    Before any git write, when the scratch volume or the repository's volume is under the declared
    `CASCADE_MIN_FREE_GIB`, sweeps finished scratch and refuses only if the volume is still short:
    a lane's cargo target dir is where the disk goes. The sweep runs inside the lock that registers
    lanes, so no lane can register between the sweep's worktree listing and its deletions. The
    scratch volume is the declared `CASCADE_SCRATCH_ROOT` (`reap.scratch_root`); undeclared, without
    its `reap.py init-root` marker, or unmounted under `CASCADE_SCRATCH_REQUIRE_MOUNT=1`, refuses
    before any git write, so a lane's
    target dir `<root>/hylla-gate-lane-<job>` never lands on an undeclared disk.
    """
    _check_job(job)
    try:
        reap._check_id("lane", job)
        scratch = reap._root(tmp_root)
    except reap.ReapError as e:
        raise WorktreeError(str(e)) from e
    sha = _git(repo, "rev-parse", "--verify", f"{base}^{{commit}}").strip()
    root = lanes_root(repo)
    os.makedirs(root, exist_ok=True)
    path = os.path.join(root, PREFIX + job)
    if os.path.exists(path):
        raise WorktreeError(f"{path} already exists; a job name is never reused while its lane lives")
    reason = lock_reason(job, pid or os.getpid())
    with _locked(repo):
        try:
            _ensure_free(repo, [scratch, common_dir(repo)], env, tmp_root,
                         free or reap.free_bytes, sweep)
        except (reap.ReapError, OSError) as e:
            raise WorktreeError(str(e)) from e
        _git(repo, "worktree", "add", "--lock", "--reason", reason, "--no-track",
             "-b", BRANCH_PREFIX + job, path, sha)
    return path


def _evidence_stat(path):
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode):
        raise WorktreeError(f"browser evidence symlink refused: {path}")
    return (info.st_dev, info.st_ino, info.st_mode, info.st_size,
            info.st_mtime_ns, info.st_ctime_ns)


def _evidence_root(path, aliases):
    """Keep descendant redirects visible while normalizing the verified OS ancestor alias."""
    original = Path(os.path.abspath(path))
    canonical = original
    for ancestor in (original, *original.parents):
        info = ancestor.lstat()
        if not stat.S_ISLNK(info.st_mode):
            if ancestor in aliases:
                raise WorktreeError(f"browser evidence platform alias changed: {ancestor}")
            continue
        target = Path("/private/var")
        if (sys.platform != "darwin" or ancestor != Path("/var")
                or original == ancestor):
            raise WorktreeError(f"browser evidence symlink refused: {ancestor}")
        link_identity = (info.st_dev, info.st_ino, info.st_mtime_ns, info.st_ctime_ns)
        link_target = os.readlink(ancestor)
        if Path(os.path.abspath(ancestor.parent / link_target)) != target:
            raise WorktreeError(f"browser evidence platform alias target mismatch: {ancestor}")
        for parent in (target, *target.parents):
            _evidence_stat(parent)
        target_identity = _evidence_stat(target)
        alias_identity = (link_identity, link_target, target_identity[:3])
        if aliases.setdefault(ancestor, alias_identity) != alias_identity:
            raise WorktreeError(f"browser evidence platform alias changed: {ancestor}")
        if ancestor.resolve(strict=True) != target or not ancestor.samefile(target):
            raise WorktreeError(f"browser evidence platform alias identity mismatch: {ancestor}")
        canonical = target / original.relative_to(ancestor)
        # Only the trusted prefix changes; neither a lane nor its evidence is realpathed.
        for parent in (canonical, *canonical.parents):
            _evidence_stat(parent)
        if not original.samefile(canonical):
            raise WorktreeError(f"browser evidence platform alias identity mismatch: {original}")
        current = ancestor.lstat()
        if (not stat.S_ISLNK(current.st_mode)
                or (current.st_dev, current.st_ino, current.st_mtime_ns, current.st_ctime_ns)
                != link_identity or os.readlink(ancestor) != link_target
                or _evidence_stat(target) != target_identity):
            raise WorktreeError(f"browser evidence platform alias changed: {ancestor}")
    return canonical


def _evidence_inventory(checkout):
    inventory, retained, empty_runs = {}, {}, []

    def inspect(path):
        identity = _evidence_stat(path)
        relative = str(path.relative_to(checkout))
        if stat.S_ISDIR(identity[2]):
            inventory[relative] = (identity, None)
            files = {}
            for child in sorted(path.iterdir()):
                files.update(inspect(child))
            return files
        if not stat.S_ISREG(identity[2]):
            raise WorktreeError(f"browser evidence is not a regular file: {path}")
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if _evidence_stat(path) != identity:
            raise WorktreeError(f"browser evidence changed while reading: {path}")
        inventory[relative] = (identity, digest)
        return {relative: {"path": relative, "bytes": identity[3], "sha256": digest}}

    def plain_directory(path):
        if not os.path.lexists(path):
            return False
        identity = _evidence_stat(path)
        if not stat.S_ISDIR(identity[2]):
            raise WorktreeError(f"browser evidence root is not a directory: {path}")
        inventory[str(path.relative_to(checkout))] = (identity, None)
        return True

    def run(path):
        files = inspect(path)
        metadata = path / ".last-run.json"
        green = False
        if os.path.lexists(metadata):
            # Unreadable metadata is not the same as an unfinished or malformed run.
            text = metadata.read_text(encoding="utf-8")
            try:
                state = json.loads(text)
            except ValueError:
                state = None
            # Match the browser sweeper: metadata alone cannot discard failure markers.
            holds_failure = any(
                child.is_dir() and any(os.path.lexists(child / marker)
                                       for marker in ("trace.zip", "pw-protocol.log"))
                for child in path.iterdir())
            green = (isinstance(state, dict) and state.get("status") == "passed"
                     and state.get("failedTests") == [] and not holds_failure)
        if not green:
            retained.update(files)
            if not files:
                empty_runs.append(str(path.relative_to(checkout)))

    if plain_directory(checkout / "app"):
        root = checkout / "app/test-results"
        if plain_directory(root):
            for candidate in sorted(root.iterdir()):
                if candidate.name.startswith("run-"):
                    if not plain_directory(candidate):
                        raise WorktreeError(f"browser run disappeared: {candidate}")
                    run(candidate)
    if plain_directory(checkout / ".hylla"):
        canonical = checkout / ".hylla/fe3b-evidence"
        if plain_directory(canonical):
            run(canonical)
    return inventory, retained, sorted(empty_runs)


def preserve_browser_evidence(repo, path, job, tmp_root=None):
    """Verify a fresh evidence copy before the cooperative lifecycle unlocks a lane.

    The lifecycle must first settle its writers. Rechecking identities and bytes catches changes
    during the transfer; it is not an atomic boundary against an uncooperative writer.
    """
    _check_job(job)
    checkout = Path(os.path.abspath(path))
    aliases = {}
    try:
        checkout = _evidence_root(checkout, aliases)
        identity = _evidence_stat(checkout)
        if not stat.S_ISDIR(identity[2]):
            raise WorktreeError(f"lane is not a plain directory: {checkout}")
        # Ancestor symlinks would make the recorded source identity ambiguous.
        for parent in checkout.parents:
            _evidence_stat(parent)
        inventory, files, empty_runs = _evidence_inventory(checkout)
        if not files and not empty_runs:
            if (_evidence_inventory(checkout) != (inventory, files, empty_runs)
                    or _evidence_stat(checkout) != identity
                    or _evidence_root(path, aliases) != checkout):
                raise WorktreeError(f"browser evidence changed before retirement: {checkout}")
            return
        head = _git(str(checkout), "rev-parse", "--verify", "HEAD^{commit}").strip()
        card = lane_config(repo).get(job, {}).get("card")
        _check_card(card)
        reap._check_card(card)
        declared_root = Path(reap._root(tmp_root))
        root = _evidence_root(declared_root, aliases)
        root_identity = _evidence_stat(root)
        for parent in (root, *root.parents):
            _evidence_stat(parent)
        key = hashlib.sha256(str(checkout).encode()).hexdigest()[:16]
        destination = root / f"{reap.EVIDENCE_PREFIX}lane-{job}-{key}"
        reap._confine(str(destination))
        # Exclusive creation also refuses our own interrupted or complete prior copy.
        destination.mkdir()
        reap.evidence(f"lane-{job}-{key}", [card], root=str(root))
        source = {"checkout": str(checkout), "job": job, "head": head, "card": card}
        for relative, row in sorted(files.items()):
            target = destination / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(checkout / relative, target, follow_symlinks=False)
            copied = _evidence_stat(target)
            if (not stat.S_ISREG(copied[2]) or copied[3] != row["bytes"]
                    or hashlib.sha256(target.read_bytes()).hexdigest() != row["sha256"]):
                raise WorktreeError(f"browser evidence copy verification failed: {target}")
            with target.open("rb") as stream:
                os.fsync(stream.fileno())
        for relative in empty_runs:
            (destination / relative).mkdir(parents=True, exist_ok=True)
        manifest = {"source": source, "files": [files[k] for k in sorted(files)],
                    "empty_runs": empty_runs}
        manifest_path = destination / "manifest.json"
        with manifest_path.open("x", encoding="utf-8") as stream:
            json.dump(manifest, stream, indent=2)
            stream.flush()
            os.fsync(stream.fileno())
        if json.loads(manifest_path.read_text(encoding="utf-8")) != manifest:
            raise WorktreeError(f"browser evidence manifest verification failed: {manifest_path}")
        if reap.evidence_cards(str(destination)) != [card]:
            raise WorktreeError(f"browser evidence card verification failed: {destination}")
        for relative, row in files.items():
            target = destination / relative
            for parent in (target, *target.parents):
                _evidence_stat(parent)
            if (target.stat().st_size != row["bytes"]
                    or hashlib.sha256(target.read_bytes()).hexdigest() != row["sha256"]):
                raise WorktreeError(f"browser evidence changed after copying: {target}")
        # File syncs alone do not persist the directory entries naming the verified copy.
        directories = [destination, *(p for p in destination.rglob("*") if p.is_dir())]
        for directory in sorted(directories, key=lambda p: len(p.parts), reverse=True) + [root]:
            _evidence_stat(directory)
            fd = os.open(directory, os.O_RDONLY | os.O_DIRECTORY)
            try:
                os.fsync(fd)
            finally:
                os.close(fd)
        if (_evidence_inventory(checkout) != (inventory, files, empty_runs)
                or _evidence_stat(checkout) != identity
                or _evidence_root(path, aliases) != checkout
                or _evidence_root(declared_root, aliases) != root
                or _evidence_stat(root)[:3] != root_identity[:3]
                or _git(str(checkout), "rev-parse", "--verify", "HEAD^{commit}").strip() != head
                or lane_config(repo).get(job, {}).get("card") != card):
            raise WorktreeError(f"browser evidence source changed during transfer: {checkout}")
    except (OSError, ValueError, reap.ReapError) as error:
        raise WorktreeError(f"browser evidence kept in locked lane {checkout}: {error}") from error


def _remove_locked_lane(repo, path, job, tmp_root=None):
    preserve_browser_evidence(repo, path, job, tmp_root)
    reason = next((lane.get("locked", "") for lane in list_lanes(repo)
                   if lane["worktree"] == str(path)), "")
    try:
        _git(repo, "worktree", "unlock", str(path), check=False)
        _git(repo, "worktree", "remove", "--force", str(path))
    except BaseException as primary:
        # Git can deregister before a partial deletion; the verified copy remains protected.
        try:
            entry = next((lane for lane in list_lanes(repo)
                          if lane["worktree"] == str(path)), None)
            if entry is not None and entry.get("locked") != reason:
                _git(repo, "worktree", "lock", "--reason", reason, str(path))
        except BaseException as error:
            message = f"FAILED to restore lock on {path}: {error}"
            primary.add_note(message)
            print(message, file=sys.stderr)
        raise


def remove(repo, job, delete_branch=True, tmp_root=None, prefix=None):
    """Remove the job's worktree, then its cargo target dirs; delete its branch only if fully merged.

    The target dirs go only once git no longer lists the worktree, and inside the lock, so a
    concurrent `create` of the same name cannot have its fresh build dir reaped. `prefix` names
    another repository's build dirs (`reap.lane_prefix`). Returns what it did.
    """
    _check_job(job)
    path = os.path.join(lanes_root(repo), PREFIX + job)
    done = []
    with _locked(repo):
        if os.path.lexists(path):
            _remove_locked_lane(repo, path, job, tmp_root)
            done.append(f"removed {path}")
        _git(repo, "worktree", "prune")
        if os.path.lexists(path) or any(
                lane["worktree"].rsplit("/", 1)[-1] == PREFIX + job for lane in list_lanes(repo)):
            done.append(f"KEPT target dirs of {job}: worktree still present")
        else:
            try:
                report = reap.reap_lane(job, root=tmp_root, repo=repo, prefix=prefix)
                done += [f"deleted {p}" for p in report["deleted"]]
                done += [f"REFUSED {p}: {why}" for p, why in report["refused"]]
            except reap.ReapError as e:
                done.append(f"REFUSED target dirs of {job}: {e}")
        if delete_branch:
            p = subprocess.run(["git", "-C", repo, "branch", "-d", BRANCH_PREFIX + job],
                               capture_output=True, text=True)
            done.append(f"deleted branch {BRANCH_PREFIX + job}" if p.returncode == 0
                        else f"KEPT branch {BRANCH_PREFIX + job}: {(p.stderr or '').strip()}")
        done += _drop_leftover_dispositions(repo)
    return done


def _drop_leftover_dispositions(repo):
    """`forget_settled`, as report lines; a failure is reported, never raised past a removal that
    already happened."""
    try:
        return [f"dropped the leftover disposition of lane {j} (git config {LANE_SECTION}.{j}.*)"
                for j in forget_settled(repo)]
    except (WorktreeError, OSError) as e:
        return [f"FAILED to drop leftover lane dispositions: {e}"]


def _alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _unmerged(repo, head, base, base_sha, base_error):
    """Why the lane at `head` holds commits `base` lacks, or cannot be shown not to; None if merged."""
    if base_error:
        return f"merge state unreadable: {base_error}"
    if not re.fullmatch(r"[0-9a-f]{40,64}", head or ""):
        return f"lane HEAD {head!r} is not a commit"
    try:
        if _yes_no(repo, "merge-base", "--is-ancestor", head, base_sha):
            return None
        unique = _git(repo, "rev-list", "--count", f"{base_sha}..{head}").strip()
    except WorktreeError as e:
        return f"merge state unreadable: {e}"
    return f"{unique} commit(s) not in {base}"


def list_worktrees(repo):
    """Every worktree git knows about, in git's order (main or bare entry first), as porcelain dicts."""
    out, cur = [], {}
    for line in _git(repo, "worktree", "list", "--porcelain").splitlines() + [""]:
        if not line:
            if cur:
                out.append(cur)
            cur = {}
            continue
        key, _, val = line.partition(" ")
        cur[key] = val
    return out


def primary_checkout(repo):
    """The main checkout's real path, as git records it: the primary worktree of an ordinary
    repository; in a bare one, which has no primary, the ONE worktree holding the default branch.
    Refuses rather than guess, since a queued run started there acts on integration state.

    The ONE rule every tool names main by, from any checkout of the repository, so a lane's copy
    of a tool acts on the same checkout main's copy does. Never a rule on folder names: a lane
    outside a `lanes` dir (an ordinary repository's `<name>-lanes`, a workflow's worktree) or a
    main worktree under another name would read as its own main, or as a path that is not one."""
    entries = list_worktrees(repo)
    if entries and "bare" not in entries[0]:
        return os.path.realpath(entries[0]["worktree"])
    branch = "refs/heads/" + default_branch(repo)
    holding = [w["worktree"] for w in entries if "bare" not in w and w.get("branch") == branch]
    if len(holding) != 1:
        raise WorktreeError(f"no single worktree holds {branch} in the bare repository "
                            f"{common_dir(repo)} (found {holding or 'none'}): cannot name the main "
                            "checkout")
    return os.path.realpath(holding[0])


def list_lanes(repo):
    """Every job worktree git knows about, with its lock reason."""
    return [w for w in list_worktrees(repo)
            if w.get("worktree", "").rsplit("/", 1)[-1].startswith(PREFIX)]


# Dirty paths a draft lists; the rest are counted, never dropped silently.
DRAFT_FILES_SHOWN = 30


def _dirty_files(path):
    lines = [line for line in _git(path, "status", "--porcelain", "--untracked-files=normal")
             .splitlines() if line.strip()]
    shown = [line[3:] if len(line) > 3 else line for line in lines[:DRAFT_FILES_SHOWN]]
    more = len(lines) - len(shown)
    return shown + ([f"(+{more} more)"] if more > 0 else [])


def _draft(job, path, branch, state, detail):
    """The card a stranded lane needs: what is held, where, and the ways out."""
    what = ("uncommitted changes" if state == "dirty" else "commits main does not have")
    listed = "\n".join(f"- `{d}`" for d in detail)
    body = (f"**Stranded lane `{job}`:** its owner is gone and it holds {what}, so `recover` "
            f"keeps it.\n\n- Lane: `{path}`\n- Branch: `{branch or 'none'}`\n\n"
            f"**What it holds:**\n{listed}\n\n**Ways out:** land it (`land.py {job}`), keep it "
            f"with a lease, or discard it (`land.py {job} --discard`). Owner: orch assigns.")
    return {"job": job, "lane": path, "branch": branch, "state": state, "detail": detail,
            "title": f"Stranded lane {job}: owner gone, {what} kept", "body": body}


def _drafts_dir():
    return os.path.join(reap.scratch_root(), reap.RECOVER_DRAFTS_DIR)


def write_card_drafts(stranded, drafts):
    """Bring `drafts` in line with `stranded`: a draft per stranded lane, written only when it
    changed and keeping the card it was posted as; a draft whose lane is no longer stranded goes.
    Returns {"dir", "new", "changed", "unchanged", "removed"}, by job."""
    result = {"dir": drafts, "new": [], "changed": [], "unchanged": [], "removed": []}
    reap._confine(drafts)
    os.makedirs(drafts, exist_ok=True)
    wanted = {d["job"]: d for d in stranded}
    for job, draft in sorted(wanted.items()):
        path = os.path.join(drafts, f"{job}.json")
        old = None
        if os.path.isfile(path):
            try:
                with open(path, encoding="utf-8") as fh:
                    old = json.load(fh)
            except (OSError, ValueError):
                old = None
        card = (old or {}).get("card")
        if old is not None and {k: v for k, v in old.items() if k != "card"} == draft:
            result["unchanged" if card else "new"].append(job)
            continue
        with tempfile.NamedTemporaryFile("w", dir=drafts, prefix=".draft-", delete=False,
                                         encoding="utf-8") as fh:
            json.dump({**draft, "card": card}, fh, indent=1)
            temporary = fh.name
        os.replace(temporary, path)
        result["changed" if card else "new"].append(job)
    for name in sorted(os.listdir(drafts)):
        if name.endswith(".json") and name[:-len(".json")] not in wanted:
            os.remove(os.path.join(drafts, name))
            result["removed"].append(name[:-len(".json")])
    return result


def carded(job, card, drafts=None):
    """Record that `job`'s draft was posted as board card `card`, so `recover` stops calling it
    new; the draft itself stays until its lane is no longer stranded."""
    _check_job(job)
    if not isinstance(card, str) or not reap._ID.fullmatch(card):
        raise WorktreeError(f"card key {card!r} is not a single safe name component")
    try:
        drafts = drafts or _drafts_dir()
    except reap.ReapError as e:
        raise WorktreeError(str(e)) from e
    path = os.path.join(drafts, f"{job}.json")
    try:
        with open(path, encoding="utf-8") as fh:
            draft = json.load(fh)
    except (OSError, ValueError) as e:
        raise WorktreeError(f"no readable card draft for {job} at {path}: {e}") from None
    draft["card"] = card
    with tempfile.NamedTemporaryFile("w", dir=drafts, prefix=".draft-", delete=False,
                                     encoding="utf-8") as fh:
        json.dump(draft, fh, indent=1)
        temporary = fh.name
    os.replace(temporary, path)
    return path


def recover(repo, remove=False, prefix=None, drafts=None):
    """Clean up after crashed jobs: a lane goes only when its owner is PROVABLY gone and it is clean.

    `prefix` names the build dirs of another repository's lanes (`reap.lane_prefix`); left out,
    they are this repository's.

    THE KILLED-JOB CASE IS THE ONLY ONE THAT MATTERS HERE — a killed agent runs no handler, so the
    lock reason's pid is the single piece of evidence left. FOUR REFUSALS, each standing alone:
    a live pid (pid reuse can only over-keep), a lock reason naming NO pid at all (a lane this
    tooling did not stamp is a lane it cannot speak for), any uncommitted change, because
    `worktree remove --force` deletes the files and a killed job's unpushed edits are work, and a
    lane HEAD that is not an ancestor of the default branch.

    A DEAD PID ALONE PROVES NOTHING ABOUT THE WORK. The stamped pid is the Claude session's, and
    every `claude --resume` restart kills it, so after a restart every lane reads as crashed. Only a
    lane that is clean AND fully merged (its HEAD reachable from the default branch, the literal
    test, never a squash heuristic) is reapable; a lane whose merge state cannot be read is kept.

    `remove=False` REPORTS. Removing a worktree is not undoable, so the caller says so explicitly.
    Leftover `BRANCH_PREFIX` branches are always report-only: an abandoned branch and an unmerged
    finished one look identical from here.
    """
    report = {"removed": [], "kept_live": [], "kept_unstamped": [], "kept_dirty": [],
              "kept_unmerged": [], "orphan_branches": [], "remove": remove}
    stranded = []
    with _locked(repo):
        try:
            base = default_branch(repo)
            base_sha, base_error = _branch_sha(repo, base), None
        except WorktreeError as e:
            base, base_sha, base_error = None, None, str(e)
        for lane in list_lanes(repo):
            path = lane["worktree"]
            m = _PID.search(lane.get("locked", ""))
            if m and _alive(int(m.group(1))):
                report["kept_live"].append(path)
                continue
            if not m:
                report["kept_unstamped"].append(path)
                continue
            job = os.path.basename(path)[len(PREFIX):]
            branch = lane.get("branch", "").removeprefix("refs/heads/")
            if os.path.isdir(path):
                try:
                    if _dirty(path):
                        report["kept_dirty"].append(path)
                        stranded.append(_draft(job, path, branch, "dirty", _dirty_files(path)))
                        continue
                except WorktreeError as e:
                    report["kept_dirty"].append(path)
                    stranded.append(_draft(job, path, branch, "dirty",
                                           [f"status unreadable: {e}"]))
                    continue
            unmerged = _unmerged(repo, lane.get("HEAD", ""), base, base_sha, base_error)
            if unmerged:
                report["kept_unmerged"].append(f"{path}: {unmerged}")
                stranded.append(_draft(job, path, branch, "unmerged", [unmerged]))
                continue
            if not remove:
                report["removed"].append(path)
                continue
            if os.path.lexists(path):
                try:
                    _remove_locked_lane(repo, path, job)
                except WorktreeError as error:
                    report["kept_dirty"].append(f"{path}: {error}")
                    continue
            else:
                _git(repo, "worktree", "unlock", path, check=False)
            report["removed"].append(path)
            # The lane's cargo target dir is the disk; the worktree is a rounding error beside it.
            job = os.path.basename(path)[len(PREFIX):]
            try:
                lane_report = reap.reap_lane(job, repo=repo, prefix=prefix)
                report["removed"] += lane_report["deleted"]
                # A refusal here is the point, not noise: the worktree is gone and something still
                # holds the target dir. Reporting it is what stops the next reader assuming it went.
                for held_path, why in lane_report["refused"]:
                    report["kept_dirty"].append(f"{held_path}: target dir kept ({why})")
            except (reap.ReapError, OSError) as e:
                report["kept_dirty"].append(f"{path}: target dirs kept ({e})")
        if remove:
            _git(repo, "worktree", "prune")
            report["dispositions"] = _drop_leftover_dispositions(repo)
        # EVERY worktree, not just prefixed lanes: a branch checked out anywhere is held, and
        # reporting a held branch as an orphan sends the next reader to delete live work.
        live = {w.get("branch", "").removeprefix("refs/heads/") for w in list_worktrees(repo)}
        for ref in _git(repo, "for-each-ref", "--format=%(refname:short)",
                        f"refs/heads/{BRANCH_PREFIX}").split():
            if ref not in live:
                report["orphan_branches"].append(ref)
    # Read after the lock: a lane kept above as "unmerged" may be one nobody accounts for.
    try:
        report["unaccounted"] = unaccounted(repo)
    except (WorktreeError, OSError) as e:
        report["unaccounted"], report["unaccounted_error"] = [], str(e)
    try:
        report["drafts"] = write_card_drafts(stranded, drafts or _drafts_dir())
    except (reap.ReapError, OSError) as e:
        report["drafts_error"] = str(e)
    return report


# Claude Code's workflow tool isolates agents here and never removes what it made.
WORKFLOW_MARK = os.sep + os.path.join(".claude", "worktrees") + os.sep
WORKFLOW_BRANCH = "worktree-"


# Network calls get a bound: a hung remote or `gh` must fail loud, never stall a sweep.
NET_TIMEOUT = 120
# Build output the repositories' .gitignore files list; anything else ignored may be a secret or notes.
BUILD_DIRS = frozenset({"target", "node_modules", "graphify-out"})
# A `gh pr list` returning this many rows may have been cut short; that is unknown, never "no PR".
GH_LIMIT = 1000


def _run(repo, *args, stdin=None, timeout=None):
    try:
        return subprocess.run(["git", "-C", repo, *args], capture_output=True, input=stdin,
                              timeout=timeout)
    except subprocess.TimeoutExpired as e:
        raise WorktreeError(f"git {' '.join(args)}: timed out after {timeout}s") from e


def _yes_no(repo, *args):
    """rc 0 is yes and rc 1 is no; anything else is an error, never read as either."""
    p = _run(repo, *args)
    if p.returncode not in (0, 1):
        raise WorktreeError(f"git {' '.join(args)}: {p.stderr.decode(errors='replace').strip()}")
    return p.returncode == 0


def _patch_ids(repo, diff_bytes):
    # --verbatim: --stable strips whitespace, so a whitespace-only difference would read as merged.
    p = _run(repo, "patch-id", "--verbatim", stdin=diff_bytes)
    if p.returncode:
        raise WorktreeError(f"git patch-id: {p.stderr.decode(errors='replace').strip()}")
    return [line.split() for line in p.stdout.decode().splitlines() if line.strip()]


def default_branch(repo):
    """origin/HEAD's branch when it exists locally, else `main`, else `master`; refuses past that."""
    p = _run(repo, "symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD")
    names = [p.stdout.decode().strip().split("/", 1)[-1]] if p.returncode == 0 else []
    for name in names + ["main", "master"]:
        if name and _yes_no(repo, "show-ref", "--verify", "--quiet", f"refs/heads/{name}"):
            return name
    raise WorktreeError("cannot determine the default branch (no origin/HEAD, main or master); "
                        "pass --base")


# Same diff flags on both sides, or equal changes would hash differently.
_DIFF = ("--no-color", "--no-ext-diff", "--no-renames")


def _base_history(repo, base, mb, cache):
    """Trees and net-patch ids of base's first-parent commits since `mb`, `mb` itself included."""
    key = (base, mb)
    if key not in cache:
        trees = {}
        for line in _git(repo, "log", "--first-parent", "--format=%H %T", f"{mb}..{base}").splitlines():
            sha, tree = line.split()
            trees.setdefault(tree, sha)
        trees.setdefault(_git(repo, "rev-parse", f"{mb}^{{tree}}").strip(), mb)
        log = _run(repo, "log", "--first-parent", "-p", "--diff-merges=first-parent", *_DIFF,
                   f"{mb}..{base}")
        if log.returncode:
            raise WorktreeError(f"git log -p: {log.stderr.decode(errors='replace').strip()}")
        patches = {}
        for pid, sha in _patch_ids(repo, log.stdout):
            patches.setdefault(pid, sha)
        cache[key] = (trees, patches)
    return cache[key]


def merged_reason(repo, base, tip, cache=None, label=None):
    """Why `tip` holds no work `base` lacks, or None. `base` and `tip` are SHAs; `label` names base.

    Squash merges defeat ancestry, so a tree or a net patch already on base's first-parent history
    since the merge-base counts too: either way deleting the branch loses nothing.
    """
    cache = {} if cache is None else cache
    name = label or base
    if _yes_no(repo, "merge-base", "--is-ancestor", tip, base):
        return f"tip is an ancestor of {name}"
    if _yes_no(repo, "diff", "--quiet", *_DIFF, base, tip):
        return f"no diff against {name}"
    p = _run(repo, "merge-base", base, tip)
    if p.returncode:
        return None
    mb = p.stdout.decode().strip()
    trees, patches = _base_history(repo, base, mb, cache)
    tree = _git(repo, "rev-parse", f"{tip}^{{tree}}").strip()
    if tree in trees:
        return f"tree equals {trees[tree][:10]} on {name}'s first-parent history (squash-merged)"
    diff = _run(repo, "diff", *_DIFF, mb, tip)
    if diff.returncode:
        raise WorktreeError(f"git diff {mb} {tip}: {diff.stderr.decode(errors='replace').strip()}")
    for pid, _ in _patch_ids(repo, diff.stdout):
        if pid in patches:
            return f"net patch equals {patches[pid][:10]} on {name} (squash-merged)"
    return None


def _dirty(path):
    # Explicit, so a worktree's `status.showUntrackedFiles=no` cannot hide untracked work: under it,
    # `git worktree remove` without --force deletes untracked files too.
    out = _git(path, "status", "--porcelain", "--untracked-files=normal")
    # `assume-unchanged` (lowercase tag) and `skip-worktree` (`S`/`s`) hide an edit from `status`,
    # and `worktree remove` deletes it. A flagged file counts whether or not it was edited: keeping
    # an unedited one costs nothing.
    hidden = [e for e in _git(path, "ls-files", "-v", "-z").split("\0")
              if e and (e[0].islower() or e[0] == "S")]
    return len([line for line in out.splitlines() if line.strip()]) + len(hidden)


def _ignored(path):
    """Ignored paths `worktree remove` would delete, less whole build-output dirs."""
    out = _git(path, "ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z")
    return [e for e in out.split("\0") if e
            and not (e.endswith("/") and e.rstrip("/").rsplit("/", 1)[-1] in BUILD_DIRS)]


def _branch_sha(repo, base):
    """The SHA of `refs/heads/<base>`, never a same-named tag's."""
    ref = "refs/heads/" + base.removeprefix("refs/heads/")
    p = _run(repo, "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}")
    if p.returncode:
        raise WorktreeError(f"no local branch {ref}")
    return p.stdout.decode().strip()


def _is_workflow(branch, path):
    return bool((path and WORKFLOW_MARK in path + os.sep) or (branch or "").startswith(WORKFLOW_BRANCH))


def _merged_or_not(repo, base_sha, tip, cache, label, extra=""):
    why = merged_reason(repo, base_sha, tip, cache, label)
    if why:
        return "MERGED", why
    unique = int(_git(repo, "rev-list", "--count", f"{base_sha}..{tip}").strip())
    return "UNMERGED", f"{unique} unique commits{extra}"


def _classify(repo, base, base_sha, units, cache):
    here = [os.path.realpath(p) for p in (repo, os.getcwd())]
    base_ref = "refs/heads/" + base
    by_ref, detached = {}, []
    for i, w in enumerate(list_worktrees(repo)):
        if "bare" in w:
            continue
        real = os.path.realpath(w["worktree"])
        # The main worktree, and any worktree the caller stands in, is never removed.
        w["protected"] = i == 0 or any(h == real or h.startswith(real + os.sep) for h in here)
        if w.get("branch"):
            by_ref[w["branch"]] = w
        elif not w["protected"]:
            detached.append(w)
    heads = [line.split(" ", 1)[::-1] for line in
             _git(repo, "for-each-ref", "--format=%(objectname) %(refname)", "refs/heads/").splitlines()]
    cands = [(ref.removeprefix("refs/heads/"), sha, by_ref.get(ref)) for ref, sha in heads
             if ref != base_ref]
    cands += [(None, w["HEAD"], w) for w in detached]
    items = []
    for branch, tip, w in cands:
        path = w["worktree"] if w else None
        exists = bool(path and os.path.isdir(path))
        it = {"branch": branch, "tip": tip, "worktree": path, "wt": w,
              "workflow": _is_workflow(branch, path), "locked": bool(w and "locked" in w),
              "dirty": _dirty(path) if exists else 0, "missing": bool(path and not exists),
              "ignored": _ignored(path) if exists else []}
        if path and os.path.basename(path).startswith(PREFIX) and it["locked"]:
            it["class"], it["reason"] = "LIVE", f"locked lane worktree ({w.get('locked') or 'no reason'})"
        elif branch and reap._owned_by(branch.removeprefix(BRANCH_PREFIX), units):
            it["class"], it["reason"] = "LIVE", "named in the reap live registry"
        else:
            it["class"], it["reason"] = _merged_or_not(
                repo, base_sha, tip, cache, base, f", {it['dirty']} uncommitted files")
            # A branch tip says nothing about the working tree: a lane at main's tip holding live
            # edits reads as merged by every tip test.
            if it["class"] == "MERGED" and it["dirty"]:
                it["class"] = "DIRTY"
                it["reason"] = f"{it['dirty']} uncommitted files; branch tip: {it['reason']}"
        items.append(it)
    return items


def default_remote(repo):
    """`origin`, else the only remote, else None; several remotes with no origin is a refusal."""
    names = _git(repo, "remote").split()
    if "origin" in names or not names:
        return "origin" if names else None
    if len(names) == 1:
        return names[0]
    raise WorktreeError(f"several remotes and no origin ({', '.join(names)}); pass --remote")


_GITHUB = re.compile(r"^(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)"
                     r"([^/]+/[^/]+?)(?:\.git)?/?$")


def gh_open_pr_heads(repo, remote):
    """Head branch names of every open pull request on the remote's GitHub repository.

    Raises when the answer is unknown, so the caller keeps every remote branch.
    """
    url = _git(repo, "remote", "get-url", remote).strip()
    m = _GITHUB.match(url)
    if not m:
        raise WorktreeError(f"{remote} ({url}) is not a GitHub remote gh can query")
    try:
        p = subprocess.run(["gh", "pr", "list", "-R", m.group(1), "--state", "open",
                            "--json", "headRefName", "--limit", str(GH_LIMIT)],
                           capture_output=True, text=True, timeout=NET_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise WorktreeError(f"gh pr list: {e}") from e
    if p.returncode:
        raise WorktreeError(f"gh pr list: {(p.stderr or p.stdout).strip()}")
    try:
        rows = json.loads(p.stdout)
        heads = {r["headRefName"] for r in rows}
    except (ValueError, TypeError, KeyError) as e:
        raise WorktreeError(f"gh pr list: unreadable output: {e}") from e
    if len(rows) >= GH_LIMIT:
        raise WorktreeError(f"gh pr list returned {len(rows)} rows, the limit; the list may be cut")
    return heads


def _ls_remote(repo, remote):
    """(default branch name or None, {branch: sha}) straight from the remote, tags excluded."""
    p = _run(repo, "ls-remote", "--symref", remote, timeout=NET_TIMEOUT)
    if p.returncode:
        raise WorktreeError(f"git ls-remote {remote}: {p.stderr.decode(errors='replace').strip()}")
    head, branches = None, {}
    for line in p.stdout.decode().splitlines():
        left, _, ref = line.partition("\t")
        if left.startswith("ref: ") and ref == "HEAD":
            head = left.removeprefix("ref: ").removeprefix("refs/heads/")
        elif ref.startswith("refs/heads/"):
            branches[ref.removeprefix("refs/heads/")] = left
    return head, branches


def _has_commit(repo, sha):
    return _run(repo, "cat-file", "-e", f"{sha}^{{commit}}").returncode == 0


def _classify_remote(repo, remote, units, pr_heads, cache):
    """Every remote branch but the remote's default one, as MERGED / OPEN-PR / LIVE / UNMERGED /
    UNDECIDABLE. Returns (remote default branch, items)."""
    head, branches = _ls_remote(repo, remote)
    if not head or head not in branches:
        why = f"{remote} advertises no default branch (HEAD)"
        return head, [{"branch": b, "tip": s, "class": "UNDECIDABLE", "reason": why}
                      for b, s in sorted(branches.items()) if b != head]
    base_sha, label = branches[head], f"{remote}/{head}"
    try:
        prs, pr_err = set(pr_heads(repo, remote)), None
    except WorktreeError as e:
        prs, pr_err = None, str(e)
    items = []
    for b, sha in sorted(branches.items()):
        if b == head:
            continue
        it = {"branch": b, "tip": sha}
        if prs is None:
            it["class"], it["reason"] = "UNDECIDABLE", f"open-PR state unknown: {pr_err}"
        elif b in prs:
            it["class"], it["reason"] = "OPEN-PR", "has an open pull request; close or merge it"
        elif reap._owned_by(b.removeprefix(BRANCH_PREFIX), units):
            it["class"], it["reason"] = "LIVE", "named in the reap live registry"
        elif not (_has_commit(repo, base_sha) and _has_commit(repo, sha)):
            it["class"], it["reason"] = "UNDECIDABLE", "commits not fetched locally (fetch to decide)"
        else:
            it["class"], it["reason"] = _merged_or_not(repo, base_sha, sha, cache, label)
        items.append(it)
    return head, items


# Pinned against repo/user config that would turn a fetch destructive. The explicit refspec keeps
# --prune inside refs/remotes/<remote>/*: a mirror's `+refs/*:refs/*` or `+refs/heads/*:refs/heads/*`
# fetch config would otherwise prune every local-only branch, and the empty --refmap stops that config
# force-updating same-named local branches as an "opportunistic" remote-tracking update.
# fetch.pruneTags would prune local tags; an auto gc could drop the just-deleted branches' commits
# under gc.pruneExpire=now.
def _fetch_prune(repo, remote):
    refspec = f"+refs/heads/*:refs/remotes/{remote}/*"
    p = _run(repo, "-c", "gc.auto=0", "-c", "maintenance.auto=false", "fetch", "--prune",
             "--no-prune-tags", "--no-tags", "--no-recurse-submodules", "--refmap=", remote, refspec,
             timeout=NET_TIMEOUT)
    if p.returncode:
        raise WorktreeError(f"git fetch --prune {remote} {refspec}: "
                            f"{p.stderr.decode(errors='replace').strip()}")


# Every spelling of a github.com repository, including the userinfo-stripped `github.com:o/r` that
# `git push --porcelain` prints for an scp-style URL. GitHub names a repository by owner/repo alone,
# so user and transport do not change which repository a URL reaches.
_GITHUB_ID = re.compile(r"^(?:https://(?:[^@/]+@)?github\.com/|ssh://(?:[^@/]+@)?github\.com/"
                        r"|(?:[^@/:]+@)?github\.com:)([^/]+/[^/]+?)(?:\.git)?/?$")


def repo_key(url):
    """What decides "same repository": `github:<owner>/<repo>` for any github.com spelling, else the
    URL verbatim. Case is kept, and any other host must match byte for byte: `alice@h:r` and
    `bob@h:r` are different home-relative repositories, so a URL whose userinfo was stripped never
    matches its original and the delete is refused."""
    m = _GITHUB_ID.match(url)
    return f"github:{m.group(1)}" if m else f"url:{url}"


def _one_url(repo, remote):
    """The remote's single fetch URL; refuses unless fetch and push reach one and the same repository.

    Classification reads the fetch URL; `pushurl`, `pushInsteadOf` or a second `url` would send the
    deletes to a repository nobody classified. A push URL differing only in GitHub spelling (the
    common https-to-ssh `pushInsteadOf`) is the same repository and passes.
    """
    urls = {kind: _git(repo, "remote", "get-url", "--all", *flags, remote).split()
            for kind, flags in (("fetch", ()), ("push", ("--push",)))}
    if (len(urls["fetch"]) != 1 or len(urls["push"]) != 1
            or repo_key(urls["push"][0]) != repo_key(urls["fetch"][0])):
        raise WorktreeError(f"{remote} fetch URLs {urls['fetch']} and push URLs {urls['push']} differ "
                            "or are several; remote deletion refused")
    return urls["fetch"][0]


_PUSH_FLAGS = ("--porcelain", "--no-follow-tags", "--no-recurse-submodules")


def _porcelain(p):
    """(the `To <url>` targets, {dst ref: status flag}) from `git push --porcelain` output."""
    tos, flags = [], {}
    for line in p.stdout.decode(errors="replace").splitlines():
        if line.startswith("To "):
            tos.append(line[3:])
        elif line[:1] and line[1:2] == "\t":
            _, _, rest = line.partition("\t")
            flags[rest.split("\t", 1)[0].rsplit(":", 1)[-1]] = line[0]
    return tos, flags


# Repository-setup keys describe the repository they sit in; applied to the empty pusher they would
# describe the wrong one. `remote.*` is what git matches a pushed URL against.
_UNCARRIED = re.compile(r"^(remote\.|extensions\.|core\.(bare|worktree|repositoryformatversion)$)",
                        re.IGNORECASE)


@contextlib.contextmanager
def _ref_free_pusher(repo):
    """A `git` runner for pushes that has no local refs of `repo` to change.

    A successful push also updates the pushing repository's remote-tracking ref for what it
    pushed, found through the fetch refspec of the remote it pushed to; since git 2.56 a push to a
    bare URL uses a configured remote whose URL uniquely matches (RelNotes/2.56.0.adoc). Under a
    `+refs/heads/*:refs/heads/*` or mirror refspec that ref IS the same-named local branch, so a
    remote delete from `repo` deletes local work. A delete sends no objects, so it runs from an
    empty bare repository instead: no git version's matching rule can reach `repo`'s refs from
    there. `repo`'s own config, minus `_UNCARRIED`, rides along in the environment (never argv:
    `http.extraHeader` can hold a token), so its `insteadOf`, `pushInsteadOf`, credential and
    transport settings still apply. `repo`'s hooks do not run; the tracked pre-push has nothing to
    check in a deletion-only push.
    """
    fmt = _git(repo, "rev-parse", "--show-object-format").strip()
    carried, listing = [], _git(repo, "config", "--local", "--includes", "--list", "-z")
    for entry in filter(None, listing.split("\0")):
        key, nl, value = entry.partition("\n")
        if not _UNCARRIED.match(key):
            carried.append((key, value if nl else "true"))
    env = dict(os.environ)
    base = int(env.get("GIT_CONFIG_COUNT") or 0)
    for i, (key, value) in enumerate(carried, base):
        env[f"GIT_CONFIG_KEY_{i}"], env[f"GIT_CONFIG_VALUE_{i}"] = key, value
    env["GIT_CONFIG_COUNT"] = str(base + len(carried))
    with tempfile.TemporaryDirectory(prefix="wt-push-") as box:
        # An empty template: a user's `init.templateDir` could otherwise install hooks here.
        _git(box, "init", "-q", "--bare", "--template=", f"--object-format={fmt}", box)

        def run(*args):
            try:
                return subprocess.run(["git", "-C", box, *args], capture_output=True, env=env,
                                      timeout=NET_TIMEOUT)
            except subprocess.TimeoutExpired as e:
                raise WorktreeError(f"git {' '.join(args)}: timed out after {NET_TIMEOUT}s") from e
        yield run


def push_target(repo, url, ref, tip, pusher=None):
    """Where `git push <url> --delete <ref>` would go, asked of git itself with every config applied.

    `url.*.pushInsteadOf` rewrites even an explicit push URL, so the URL passed is not evidence of the
    destination; a dry run's `To` line is. Asked of the same pusher the real delete uses, so both
    see one config. Raises unless exactly one target is named.
    """
    if pusher is None:
        with _ref_free_pusher(repo) as own:
            return push_target(repo, url, ref, tip, own)
    p = pusher("push", "--dry-run", *_PUSH_FLAGS, f"--force-with-lease={ref}:{tip}", url,
               "--delete", ref)
    tos, _ = _porcelain(p)
    if len(set(tos)) != 1:
        raise WorktreeError(f"dry-run push to {url} named targets {tos}, not exactly one: "
                            f"{p.stderr.decode(errors='replace').strip()}")
    return tos[0]


def _delete_remote_merged(repo, remote, head, items):
    """Push-delete each MERGED remote branch, leased to its classified tip; never the default.

    Pushes to the URL, never the remote name (`remote.<r>.mirror` would refuse every refspec), and
    from `_ref_free_pusher`, never from `repo`: a push from `repo` also deletes the local ref the
    remote's fetch refspec maps the branch to, which in a mirror or `+refs/heads/*:refs/heads/*`
    clone is the same-named local branch and its unpushed commits.

    Each delete first asks git where it would push (`push_target`) and is refused unless that is the
    classified fetch URL's repository (`repo_key`); the real push's own `To` line is checked again,
    and a delete that landed elsewhere anyway is reported as such, never as success.
    """
    url = _one_url(repo, remote)
    merged = [i for i in items if i["class"] == "MERGED"]
    if not merged:
        return []
    with _ref_free_pusher(repo) as pusher:
        return _push_deletes(repo, remote, head, merged, url, pusher)


def _push_deletes(repo, remote, head, merged, url, pusher):
    want = repo_key(url)
    acts = []
    for it in merged:
        b = it["branch"]
        if b == head:
            acts.append(f"KEPT remote {remote}/{b}: the default branch")
            continue
        ref = f"refs/heads/{b}"
        try:
            to = push_target(repo, url, ref, it["tip"], pusher)
        except WorktreeError as e:
            acts.append(f"KEPT remote {remote}/{b}: push target unverifiable: {e}")
            continue
        if repo_key(to) != want:
            acts.append(f"KEPT remote {remote}/{b}: a push would go to {to}, not the classified {url}")
            continue
        p = pusher("push", *_PUSH_FLAGS, f"--force-with-lease={ref}:{it['tip']}", url,
                   "--delete", ref)
        tos, flags = _porcelain(p)
        if any(repo_key(t) != want for t in tos):
            acts.append(f"FAILED remote {remote}/{b}: the push went to {tos}, not the classified "
                        f"{url} (status {flags.get(ref, '?')})")
        elif p.returncode == 0 and tos and flags.get(ref) == "-":
            acts.append(f"deleted remote branch {remote}/{b} (was {it['tip'][:10]})")
        else:
            out = (p.stderr + p.stdout).decode(errors="replace").strip()
            acts.append(f"KEPT remote {remote}/{b}: {out}")
    return acts


def _delete_merged(repo, items):
    """Remove each MERGED worktree without --force, then its branch; report everything it keeps."""
    acts = []
    for it in (i for i in items if i["class"] == "DIRTY"):
        name = it["branch"] or f"(detached {it['tip'][:10]})"
        acts.append(f"KEPT {name}: worktree {it['worktree']} has {it['dirty']} uncommitted files "
                    "(DIRTY is never deleted)")
    for it in (i for i in items if i["class"] == "MERGED"):
        w, name = it["wt"], it["branch"] or f"(detached {it['tip'][:10]})"
        if w:
            path = w["worktree"]
            if w["protected"]:
                acts.append(f"KEPT {name}: {path} is the main worktree or holds the caller")
                continue
            if it["locked"]:
                acts.append(f"KEPT {name}: worktree {path} is locked ({w.get('locked') or 'no reason'})")
                continue
            if it["dirty"]:
                acts.append(f"KEPT {name}: worktree {path} has {it['dirty']} uncommitted files")
                continue
            if it["ignored"]:
                shown = ", ".join(it["ignored"][:5]) + (" ..." if len(it["ignored"]) > 5 else "")
                acts.append(f"KEPT {name}: worktree {path} has {len(it['ignored'])} ignored paths "
                            f"that are not build output ({shown})")
                continue
            if it["missing"]:
                _git(repo, "worktree", "prune")
            else:
                job = os.path.basename(path).removeprefix(PREFIX)
                try:
                    preserve_browser_evidence(repo, path, job)
                except WorktreeError as error:
                    acts.append(f"KEPT {name}: {error}")
                    continue
                p = _run(repo, "worktree", "remove", path)
                if p.returncode:
                    acts.append(f"KEPT {name}: git worktree remove {path}: "
                                f"{p.stderr.decode(errors='replace').strip()}")
                    continue
            acts.append(f"removed worktree {path}")
        if it["branch"]:
            now = _run(repo, "rev-parse", "--verify", "--quiet", f"refs/heads/{it['branch']}")
            if now.stdout.decode().strip() != it["tip"]:
                acts.append(f"KEPT branch {it['branch']}: tip moved since it was classified")
                continue
            p = _run(repo, "branch", "-D", it["branch"])
            acts.append(f"deleted branch {it['branch']} (was {it['tip'][:10]})" if p.returncode == 0
                        else f"KEPT branch {it['branch']}: {p.stderr.decode(errors='replace').strip()}")
    return acts


def stale(repo=None, base=None, delete=False, registry=None, remote=None, delete_remote=False,
          pr_heads=None):
    """Local branches and non-main worktrees as MERGED / DIRTY / LIVE / UNMERGED, and the default remote's
    branches as MERGED / OPEN-PR / LIVE / UNMERGED / UNDECIDABLE.

    `delete` removes local MERGED only, under the lane lock, re-checking dirt, ignored files and tip at
    the moment of removal; a dirty worktree is never forced. `delete_remote` fetches with --prune
    into `refs/remotes/<remote>/*` only, then push-deletes remote MERGED only. Everything else is reported, never touched. A remote that
    cannot be read is `remote_error`, reported beside the local result rather than hiding it.
    """
    repo = repo or reap.REPO
    base = (base or default_branch(repo)).removeprefix("refs/heads/")
    base_sha = _branch_sha(repo, base)
    try:
        units = reap.live_units(registry or reap.registry_path(repo))
    except reap.ReapError as e:
        raise WorktreeError(str(e)) from e
    cache = {}
    with (_locked(repo) if delete else contextlib.nullcontext()):
        items = _classify(repo, base, base_sha, units, cache)
        actions = _delete_merged(repo, items) + _drop_leftover_dispositions(repo) if delete else []
    report = {"repo": repo, "base": base, "items": items, "actions": actions, "delete": delete,
              "remote": None, "remote_base": None, "remote_items": [], "remote_actions": [],
              "remote_error": None, "delete_remote": delete_remote}
    try:
        remote = remote or default_remote(repo)
        report["remote"] = remote
        if remote:
            if delete_remote:
                _one_url(repo, remote)
                _fetch_prune(repo, remote)
            head, ritems = _classify_remote(repo, remote, units, pr_heads or gh_open_pr_heads, cache)
            report["remote_base"], report["remote_items"] = head, ritems
            if delete_remote:
                report["remote_actions"] = _delete_remote_merged(repo, remote, head, ritems)
    except WorktreeError as e:
        report["remote_error"] = str(e)
    return report


def format_stale(report):
    def line(it):
        where = f"  worktree {it['worktree']}" if it["worktree"] else ""
        where += " (dir missing)" if it["missing"] else ""
        where += f" ({len(it['ignored'])} ignored non-build paths)" if it.get("ignored") else ""
        return f"{it['class']:<8} {it['branch'] or '(detached ' + it['tip'][:10] + ')'}: {it['reason']}{where}"

    items = report["items"]
    out = [f"stale report for {report['repo']} (default branch {report['base']})"]
    out += [line(it) for it in items] or [f"nothing besides {report['base']}"]
    wf = [it for it in items if it["workflow"]]
    out.append(f"workflow-tool worktrees/branches ({WORKFLOW_MARK.strip(os.sep)}/*, {WORKFLOW_BRANCH}*): "
               f"{len(wf)}")
    out += ["  " + line(it) for it in wf]
    out += report["actions"]
    counts = {c: sum(it["class"] == c for it in items) for c in ("MERGED", "DIRTY", "LIVE", "UNMERGED")}
    out.append("summary: " + ", ".join(f"{k.lower()} {v}" for k, v in counts.items())
               + ("" if report["delete"] else "; report only (stale --delete removes MERGED)"))
    rem = report.get("remote")
    if not rem and not report.get("remote_error"):
        out.append("remote: none configured")
        return "\n".join(out)
    out.append(f"remote {rem} (default branch {report.get('remote_base') or 'unknown'})")
    ritems = report.get("remote_items", [])
    out += [f"{it['class']:<11} {rem}/{it['branch']}: {it['reason']}" for it in ritems]
    if not ritems and not report.get("remote_error"):
        out.append(f"nothing besides {rem}/{report.get('remote_base')}")
    out += report.get("remote_actions", [])
    if report.get("remote_error"):
        out.append(f"FAILED remote report: {report['remote_error']}")
    rcounts = {c: sum(it["class"] == c for it in ritems)
               for c in ("MERGED", "OPEN-PR", "LIVE", "UNMERGED", "UNDECIDABLE")}
    out.append("remote summary: " + ", ".join(f"{k.lower()} {v}" for k, v in rcounts.items())
               + ("" if report.get("delete_remote")
                  else "; report only (stale --delete-remote removes MERGED)"))
    return "\n".join(out)


# ------------------------------------------------------------------ lane dispositions
#
# EVERY UNMERGED LANE HAS A DECLARED DISPOSITION, OR IT IS UNACCOUNTED. Committing a lane's work
# took it off every other signal (clean, so not "parked"; unmerged, so not "to reap"), and a dead
# owner pid says nothing about abandonment because every `claude --resume` kills it. So the
# disposition is declared and stored where plain git reads it, the common config every worktree
# shares: `lane.<job>.card` (the board card the lane serves, set at mint), `lane.<job>.lease` (a
# day from the last mint, commit or lane command), and a KEEP (`keep` expiry, `keepcard`,
# `keepruling`) for a lane meant to outlive its lease. A `work/*` branch holding commits main lacks,
# with neither a standing lease nor a standing keep, is UNACCOUNTED: `lanes.py new` refuses over it,
# the Stop hook will not let the orchestrator's turn end over it, and every listing names it.

LANE_SECTION = "lane"
LEASE_S = 24 * 3600
KEEP_S = 7 * 24 * 3600
# A board card key: what `lanes.py new --card` and `keep --card` record.
_CARD = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,79}$")
RULING_MAX = 200
# A concurrent writer holds `config.lock` for milliseconds; git refuses rather than waits.
CONFIG_TRIES = 40
# Set to `off` to silence the Stop hook in a session that must end with a lane unaccounted.
STOP_OFF_VAR = "HYLLA_UNLANDED_STOP"
# The ways out, in the order a reader should consider them; {job} and {base} are filled in.
WAYS_OUT = (
    "land it:     python3 -B .claude/tools/land.py {job} -m \"type(scope): subject\"",
    "discard it:  git tag archive/{job} work/{job} && python3 -B .claude/tools/land.py {job} --discard",
    "keep it:     python3 -B .claude/tools/lanes.py keep {job} --card <key> --ruling <DL or card> "
    "[--until YYYY-MM-DD]",
    "still busy:  python3 -B .claude/tools/lanes.py renew {job} [--card <key>]",
)


def _config_file(repo):
    return os.path.join(common_dir(repo), "config")


def _config(repo, *args):
    """`git config --file <common config> ...`, retried while another writer holds its lock."""
    for _ in range(CONFIG_TRIES):
        p = subprocess.run(["git", "config", "--file", _config_file(repo), *args],
                           capture_output=True, text=True)
        if "lock" not in p.stderr:
            return p
        time.sleep(0.05)
    raise WorktreeError(f"git config {' '.join(args)}: {p.stderr.strip()}")


def _set(repo, job, key, value):
    p = _config(repo, f"{LANE_SECTION}.{job}.{key}", value)
    if p.returncode:
        raise WorktreeError(f"git config {LANE_SECTION}.{job}.{key}: {p.stderr.strip()}")


def _iso(ts):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(ts))


def _parse_time(text):
    """Epoch seconds of an ISO time or a date (the END of that day, UTC); None when unreadable."""
    import datetime
    text = (text or "").strip()
    try:
        if re.fullmatch(r"\d{4}-\d{2}-\d{2}", text):
            day = datetime.datetime.strptime(text, "%Y-%m-%d").replace(tzinfo=datetime.timezone.utc)
            return day.timestamp() + 24 * 3600 - 1
        stamp = datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    if stamp.tzinfo is None:
        return None
    return stamp.timestamp()


def _check_card(card):
    if not isinstance(card, str) or not _CARD.fullmatch(card):
        raise WorktreeError(f"card {card!r} is not a board card key (letters, digits, `._:/-`, no "
                            "spaces): name the card this lane serves")


def lane_config(repo):
    """{job: {key: value}} for every `lane.<job>.*` in the common config."""
    p = _config(repo, "--get-regexp", rf"^{LANE_SECTION}\.")
    if p.returncode == 1:
        return {}
    if p.returncode:
        raise WorktreeError(f"git config --get-regexp {LANE_SECTION}: {p.stderr.strip()}")
    out = {}
    for line in p.stdout.splitlines():
        name, _, value = line.partition(" ")
        rest = name[len(LANE_SECTION) + 1:]
        job, _, key = rest.rpartition(".")
        if job:
            out.setdefault(job, {})[key] = value
    return out


def forget(repo, job):
    """Drop the lane's whole disposition; nothing recorded is not an error."""
    p = _config(repo, "--remove-section", f"{LANE_SECTION}.{job}")
    if p.returncode and "no such section" not in p.stderr.lower():
        raise WorktreeError(f"git config --remove-section {LANE_SECTION}.{job}: {p.stderr.strip()}")


def forget_settled(repo, dry_run=False):
    """Drop every disposition nothing still needs; returns the jobs dropped (or that would be).

    A disposition answers for a lane's unmerged work, so it stays while its lane's worktree is
    registered, or while `work/<job>` holds a commit the default branch lacks. Once the lane is
    removed and its branch is gone or merged, it is left over, and a later lane of the same name
    must not inherit it. The caller holds the worktrees lock, so no lane is mid-mint (`lanes.py`
    registers the worktree before it records the card). When the default branch cannot be read,
    only dispositions whose branch is gone are dropped.
    """
    conf = lane_config(repo)
    if not conf:
        return []
    registered = {os.path.basename(w["worktree"])[len(PREFIX):] for w in list_lanes(repo)}
    try:
        base_sha = _branch_sha(repo, default_branch(repo))
    except WorktreeError:
        base_sha = None
    dropped = []
    for job in sorted(conf):
        if job in registered:
            continue
        tip = _run(repo, "rev-parse", "--verify", "--quiet",
                   f"refs/heads/{BRANCH_PREFIX}{job}^{{commit}}").stdout.decode().strip()
        if tip and (base_sha is None or not _yes_no(repo, "merge-base", "--is-ancestor", tip,
                                                     base_sha)):
            continue
        if not dry_run:
            forget(repo, job)
        dropped.append(job)
    return dropped


def _check_note(key, value):
    """A lane's owner or next step (`lanes.py note`): one line a git config value holds."""
    # A leading `-` would reach `git config` as an option, not a value.
    if not isinstance(value, str) or not value.strip() or "\n" in value or "\r" in value \
            or len(value) > RULING_MAX or value.strip().startswith("-"):
        raise WorktreeError(f"{key} {value!r} is not one non-empty line of at most {RULING_MAX} "
                            "characters that does not start with `-`")


def record_mint(repo, job, card, now=None, owner=None):
    """A new lane's disposition: its card, a day's lease and, given one, its owner session,
    replacing anything an earlier lane of the same name left behind."""
    _check_job(job)
    _check_card(card)
    if owner is not None:
        _check_note("owner", owner)
    now = time.time() if now is None else now
    forget(repo, job)
    _set(repo, job, "card", card)
    _set(repo, job, "lease", _iso(now + LEASE_S))
    if owner is not None:
        _set(repo, job, "owner", owner.strip())


def renew(repo, job, card=None, now=None):
    """Lease the lane for another day. Returns the new expiry. A lane with no card must name one."""
    _check_job(job)
    now = time.time() if now is None else now
    if card is not None:
        _check_card(card)
        _set(repo, job, "card", card)
    elif not lane_config(repo).get(job, {}).get("card"):
        raise WorktreeError(f"lane {job} records no card: pass --card <the card it serves>")
    until = now + LEASE_S
    _set(repo, job, "lease", _iso(until))
    return until


def keep(repo, job, card, ruling, until=None, now=None):
    """Keep an unmerged lane past its lease, by a card and a ruling, until a date (default seven
    days). Returns the expiry. The expiry is written last, so a keep cut short is no keep."""
    _check_job(job)
    _check_card(card)
    now = time.time() if now is None else now
    if not isinstance(ruling, str) or not ruling.strip() or "\n" in ruling \
            or len(ruling) > RULING_MAX:
        raise WorktreeError("--ruling names the DL entry or card that rules this lane be kept, on "
                            f"one line of at most {RULING_MAX} characters")
    if until is None:
        expiry = now + KEEP_S
    else:
        expiry = _parse_time(until)
        if expiry is None:
            raise WorktreeError(f"--until {until!r} is not a date (YYYY-MM-DD) or an ISO time with a "
                                "zone")
        if expiry <= now:
            raise WorktreeError(f"--until {until!r} is already past")
    if _run(repo, "rev-parse", "--verify", "--quiet",
            f"refs/heads/{BRANCH_PREFIX}{job}").returncode:
        raise WorktreeError(f"no branch {BRANCH_PREFIX}{job}: nothing to keep")
    _set(repo, job, "keepcard", card)
    _set(repo, job, "keepruling", ruling.strip())
    _set(repo, job, "keep", _iso(expiry))
    return expiry


def job_of_checkout(repo, checkout):
    """The job whose lane `checkout` is, or None for any other checkout."""
    real = os.path.realpath(checkout)
    name = os.path.basename(real)
    if os.path.dirname(real) != os.path.realpath(lanes_root(repo)) or not name.startswith(PREFIX):
        return None
    return name[len(PREFIX):]


def lease_from_checkout(checkout, now=None):
    """What the post-commit hook runs: renew the lease of the lane `checkout` is. Returns the job,
    or None when `checkout` is not a lane."""
    job = job_of_checkout(checkout, checkout)
    if job is None or not _JOB.fullmatch(job):
        return None
    now = time.time() if now is None else now
    _set(checkout, job, "lease", _iso(now + LEASE_S))
    return job


def _squash_landed(repo, base_sha, tip, cache):
    """True when `tip` is on base in content though not in history: no diff against base, or its
    tree is one of base's first-parent trees since the merge-base.

    WHY NOT `merged_reason`'s net-patch arm: it reads `git log -p` of base since each branch point,
    measured at 0.2-5.8 s per unmerged branch here, and this runs at every turn's end. Landings
    merge with --no-ff, so a squash merge is rare; one whose tree differs reads as unaccounted,
    which refuses more, never less, and `land.py --discard` ends it.
    """
    if _yes_no(repo, "diff", "--quiet", *_DIFF, base_sha, tip):
        return True
    p = _run(repo, "merge-base", base_sha, tip)
    if p.returncode:
        return False
    mb = p.stdout.decode().strip()
    if (base_sha, mb) not in cache:
        trees = {_git(repo, "rev-parse", f"{mb}^{{tree}}").strip()}
        trees.update(line for line in _git(repo, "log", "--first-parent", "--format=%T",
                                           f"{mb}..{base_sha}").split())
        cache[(base_sha, mb)] = trees
    return _git(repo, "rev-parse", f"{tip}^{{tree}}").strip() in cache[(base_sha, mb)]


def unlanded(repo, now=None):
    """Every `work/*` branch holding commits the default branch lacks, oldest last commit first.

    Each item: job, branch, ahead, last (its tip's commit time), card, state, until, detail.
    State is `leased` or `kept` while that disposition stands, else UNACCOUNTED. A branch with no
    standing disposition is checked for a squash merge (`_squash_landed`) before it is called
    unaccounted; a leased or kept one is not, since nothing refuses over it. Raises when the
    default branch cannot be read: an unreadable merge state is never "nothing unlanded".
    """
    now = time.time() if now is None else now
    base = default_branch(repo)
    base_sha = _branch_sha(repo, base)
    conf = lane_config(repo)
    refs = _git(repo, "for-each-ref", "--format=%(objectname) %(committerdate:unix) %(refname)",
                f"refs/heads/{BRANCH_PREFIX}")
    cache, items = {}, []
    for line in refs.splitlines():
        tip, stamp, ref = line.split(" ", 2)
        job = ref[len("refs/heads/" + BRANCH_PREFIX):]
        if _yes_no(repo, "merge-base", "--is-ancestor", tip, base_sha):
            continue
        d = conf.get(job, {})
        lease, kept = _parse_time(d.get("lease")), _parse_time(d.get("keep"))
        if lease is not None and lease > now:
            state, until = "leased", lease
            detail = f"leased until {_iso(lease)}"
        elif kept is not None and kept > now and d.get("keepcard") and d.get("keepruling"):
            state, until = "kept", kept
            detail = (f"kept until {_iso(kept)} by card {d['keepcard']}, ruling "
                      f"{d['keepruling']}")
        else:
            if _squash_landed(repo, base_sha, tip, cache):
                continue
            state, until = "UNACCOUNTED", None
            lapsed = [f"lease ended {_iso(lease)}" if lease is not None else "no lease"]
            if kept is not None:
                lapsed.append(f"keep ended {_iso(kept)}")
            detail = "UNACCOUNTED (" + ", ".join(lapsed) + ")"
        ahead = int(_git(repo, "rev-list", "--count", f"{base_sha}..{tip}").strip())
        items.append({"job": job, "branch": BRANCH_PREFIX + job, "ahead": ahead, "base": base,
                      "last": int(stamp), "card": d.get("card"), "state": state, "until": until,
                      "detail": detail})
    items.sort(key=lambda it: it["last"])
    return items


def unaccounted(repo, now=None):
    return [it for it in unlanded(repo, now) if it["state"] == "UNACCOUNTED"]


def lane_rows(repo, now=None):
    """(live, kept) registered lanes, each oldest last commit first, for the temporary lane cap and
    board (card lanes-cap-reorder-view-2026-11-07).

    Kept: a standing keep. Live: otherwise, unmerged into the default branch or on a live lease;
    a merged lane whose lease lapsed is neither, since it holds nothing and nobody works it, and
    neither is a squash-landed one (`_squash_landed`, as `unlanded` tests it). Each item carries
    what `describe` reads, plus tip, behind, owner, next and `unreadable`. Raises when the default
    branch or the lane list cannot be read.

    A lane whose HEAD git cannot resolve is LIVE, `unreadable` set and named in `detail`: another
    mint's `worktree add` briefly lists its new lane with a null HEAD, and nothing here can tell
    that apart from a broken lane. Counting it refuses more, never less, and one half-made lane
    must not stop every mint and view with "cannot tell which lanes are live".
    """
    now = time.time() if now is None else now
    base = default_branch(repo)
    base_sha = _branch_sha(repo, base)
    conf = lane_config(repo)
    live, kept, cache = [], [], {}
    for w in list_lanes(repo):
        job = os.path.basename(w["worktree"])[len(PREFIX):]
        tip = w.get("HEAD", "")
        branch = w.get("branch", "").removeprefix("refs/heads/") or "(detached HEAD)"
        d = conf.get(job, {})
        lease, keep_until = _parse_time(d.get("lease")), _parse_time(d.get("keep"))
        leased = lease is not None and lease > now
        detail = (f"leased until {_iso(lease)}" if leased else
                  f"lease ended {_iso(lease)}" if lease is not None else "no lease")
        counts = last = None
        if re.fullmatch(r"[0-9a-f]{40,64}", tip) and tip.strip("0"):
            p = _run(repo, "rev-list", "--left-right", "--count", f"{base_sha}...{tip}")
            q = _run(repo, "log", "-1", "--format=%ct", tip)
            if not p.returncode and not q.returncode:
                counts = [int(n) for n in p.stdout.decode().split()]
                last = int(q.stdout.decode().strip())
        if counts is None:
            # Sorted newest, since a half-made lane is the likeliest cause; "?" keeps the
            # unknown counts from reading as zero, which would offer the reap way out.
            live.append({"job": job, "branch": branch, "tip": tip, "ahead": "?", "behind": "?",
                         "base": base, "last": int(now), "card": d.get("card"),
                         "owner": d.get("owner"), "next": d.get("next"), "unreadable": True,
                         "detail": f"HEAD {tip!r} unreadable (a mint may be mid-add; counted "
                                   f"live), {detail}"})
            continue
        behind, ahead = counts
        item = {"job": job, "branch": branch, "tip": tip, "ahead": ahead, "behind": behind,
                "base": base, "last": last, "card": d.get("card"), "owner": d.get("owner"),
                "next": d.get("next"), "unreadable": False, "detail": detail}
        if keep_until is not None and keep_until > now and d.get("keepcard") \
                and d.get("keepruling"):
            kept.append(item)
        elif leased or (ahead and not _squash_landed(repo, base_sha, tip, cache)):
            live.append(item)
    live.sort(key=lambda it: it["last"])
    kept.sort(key=lambda it: it["last"])
    return live, kept


def _age(seconds):
    seconds = max(0, int(seconds))
    if seconds >= 2 * 86400:
        return f"{seconds // 86400}d"
    if seconds >= 3600:
        return f"{seconds // 3600}h"
    return f"{seconds // 60}m"


def describe(item, now=None):
    now = time.time() if now is None else now
    return (f"{item['branch']}: {item['ahead']} commit(s) not in {item['base']}, last commit "
            f"{_age(now - item['last'])} ago, card {item['card'] or 'none'}, {item['detail']}")


def format_refusal(items, now=None):
    """Each unaccounted lane, and every way out of it."""
    lines = []
    for it in items:
        lines.append(describe(it, now))
        lines += ["    " + w.format(job=it["job"]) for w in WAYS_OUT]
    return "\n".join(lines)


def format_session(items, now=None):
    """What the SessionStart hook puts in the orchestrator's context; empty when nothing waits."""
    if not items:
        return ""
    bad = [it for it in items if it["state"] == "UNACCOUNTED"]
    head = (f"UNLANDED LANES: {len(items)} work/* branch(es) hold commits main lacks; "
            f"{len(bad)} UNACCOUNTED (`lanes.py new` refuses while any is).")
    lines = [head] + ["  " + describe(it, now) for it in items]
    if bad:
        lines.append("Ways out for each UNACCOUNTED lane:")
        lines += ["    " + w.format(job="<job>") for w in WAYS_OUT]
    return "\n".join(lines)


def stop_decision(items, now=None):
    """The Stop hook's block, or None when every unmerged lane is accounted for."""
    bad = [it for it in items if it["state"] == "UNACCOUNTED"]
    if not bad:
        return None
    return {"decision": "block",
            "reason": (f"{len(bad)} lane(s) hold unmerged work with no standing lease or keep. "
                       "Land, discard, keep or renew each before ending the turn (a keep that waits "
                       "on the developer names his Q: card as its ruling):\n"
                       + format_refusal(bad, now))}


def hook(repo, which, stdin_text, environ=None):
    """(exit status, stdout, stderr) for `unlanded --hook <which>`.

    Stop BLOCKS when it cannot read the lanes, for any reason: a turn that ends over a lane list
    nobody could read is the silent case this hook exists to end. It still blocks at most once per
    stop, since `stop_hook_active` is read first. Input that is not a JSON object cannot say
    whether this stop already continues from a block, so it is reported and never blocks: blocking
    there could hold every stop forever.
    """
    environ = os.environ if environ is None else environ
    if which == "stop":
        try:
            event = json.loads(stdin_text or "{}")
            if not isinstance(event, dict):
                raise ValueError("not a JSON object")
        except ValueError as e:
            return 1, "", f"unlanded stop hook: unreadable hook input ({e}); not blocking\n"
        if event.get("stop_hook_active") or environ.get(STOP_OFF_VAR) == "off":
            return 0, "", ""
        try:
            decision = stop_decision(unlanded(repo))
        except Exception as e:  # noqa: BLE001 - every failure to read the lanes blocks, loudly
            decision = {"decision": "block",
                        "reason": (f"The unlanded-lane check cannot read the lanes of {repo} "
                                   f"({type(e).__name__}: {e}), so whether a lane holds unmerged "
                                   "work nobody accounts for is unknown. Run `python3 -B "
                                   ".claude/tools/worktrees.py unlanded` and fix what it reports "
                                   f"before ending the turn ({STOP_OFF_VAR}=off silences this "
                                   "hook).")}
        return 0, (json.dumps(decision) + "\n") if decision else "", ""
    try:
        text = format_session(unlanded(repo))
    except (WorktreeError, OSError) as e:
        text = f"UNLANDED LANES: could not be read ({e}); run `worktrees.py unlanded` by hand."
    return 0, (text + "\n") if text else "", ""


USAGE = ("usage: worktrees.py stale [--delete] [--delete-remote] [--repo PATH] [--base BRANCH] "
         "[--remote NAME]\n       worktrees.py recover [--remove] [--repo PATH]\n"
         "       worktrees.py carded <job> <card>\n"
         "       worktrees.py unlanded [--repo PATH] [--hook session-start|stop]\n"
         "       worktrees.py lease --checkout DIR")


def format_recover(report):
    verb = "removed" if report["remove"] else "would remove (pass --remove)"
    lines = [f"{verb}: {p}" for p in report["removed"]]
    for key, why in (("kept_live", "owner still runs"),
                     ("kept_unstamped", "lock reason names no pid: not this tooling's to remove"),
                     ("kept_dirty", "uncommitted changes")):
        lines += [f"keep {p}: {why}" for p in report[key]]
    bad = {it["job"]: it for it in report.get("unaccounted", [])}
    shown = set()
    for entry in report["kept_unmerged"]:
        path = entry.split(": ", 1)[0]
        job = os.path.basename(path)[len(PREFIX):]
        if job in bad:
            shown.add(job)
            lines.append(f"UNACCOUNTED {entry}: no standing lease or keep; land, discard, keep or "
                         f"renew it (`worktrees.py unlanded` lists the ways out)")
        else:
            lines.append(f"keep {entry} (unmerged work; a dead pid alone never reaps it)")
    lines += [f"UNACCOUNTED {describe(it)}" for job, it in sorted(bad.items()) if job not in shown]
    if report.get("unaccounted_error"):
        lines.append(f"UNACCOUNTED lanes could not be read: {report['unaccounted_error']}")
    lines += [f"orphan branch (never auto-deleted): {b}" for b in report["orphan_branches"]]
    lines += report.get("dispositions", [])
    drafts = report.get("drafts")
    if drafts and (drafts["new"] or drafts["changed"]):
        lines.append(
            f"card drafts in {drafts['dir']}: {len(drafts['new'])} new "
            f"({', '.join(drafts['new']) or 'none'}), {len(drafts['changed'])} changed "
            f"({', '.join(drafts['changed']) or 'none'}); post each new one as a card, then "
            "`worktrees.py carded <job> <card>`")
    if report.get("drafts_error"):
        lines.append(f"card drafts not written: {report['drafts_error']}")
    return "\n".join(lines) or "no crashed lanes, no orphan branches"


def main(argv):
    if argv and argv[0] in ("unlanded", "lease"):
        opts, kw = list(argv[1:]), {}
        while opts:
            flag = opts.pop(0)
            if flag in ("--repo", "--hook", "--checkout") and opts:
                kw[flag[2:]] = opts.pop(0)
            else:
                print(USAGE, file=sys.stderr)
                return 2
        if argv[0] == "lease":
            if set(kw) != {"checkout"}:
                print(USAGE, file=sys.stderr)
                return 2
            lease_from_checkout(kw["checkout"])
            return 0
        if "checkout" in kw or kw.get("hook") not in (None, "session-start", "stop"):
            print(USAGE, file=sys.stderr)
            return 2
        repo = kw.get("repo", reap.REPO)
        if kw.get("hook"):
            stdin_text = sys.stdin.read() if not sys.stdin.isatty() else ""
            rc, out, err = hook(repo, kw["hook"], stdin_text)
            sys.stdout.write(out)
            sys.stderr.write(err)
            return rc
        items = unlanded(repo)
        bad = [it for it in items if it["state"] == "UNACCOUNTED"]
        print("\n".join(describe(it) for it in items) or "no unlanded lanes")
        if bad:
            print("\nWays out for each UNACCOUNTED lane:\n" + format_refusal(bad))
        return 1 if bad else 0
    if len(argv) == 3 and argv[0] == "carded":
        print(f"draft for {argv[1]} recorded as card {argv[2]}: {carded(argv[1], argv[2])}")
        return 0
    if argv and argv[0] == "recover":
        opts, kw = list(argv[1:]), {}
        while opts:
            flag = opts.pop(0)
            if flag == "--remove":
                kw["remove"] = True
            elif flag == "--repo" and opts:
                kw["repo"] = opts.pop(0)
            else:
                print(USAGE, file=sys.stderr)
                return 2
        repo = kw.pop("repo", reap.REPO)
        # Another repository's lanes build into its own prefix; reaping them under this
        # repository's would hand every same-named Hylla build dir to the deleter.
        if kw.get("remove") and os.path.realpath(repo) != os.path.realpath(reap.REPO):
            try:
                kw["prefix"] = reap.lane_prefix(repo)
            except reap.ReapError as e:
                raise WorktreeError(str(e)) from e
        print(format_recover(recover(repo, **kw)))
        return 0
    if not argv or argv[0] != "stale":
        print(USAGE, file=sys.stderr)
        return 2
    opts, kw = list(argv[1:]), {}
    while opts:
        flag = opts.pop(0)
        if flag in ("--delete", "--delete-remote"):
            kw[flag[2:].replace("-", "_")] = True
        elif flag in ("--repo", "--base", "--remote") and opts:
            kw[flag[2:]] = opts.pop(0)
        else:
            print(USAGE, file=sys.stderr)
            return 2
    report = stale(**kw)
    print(format_stale(report))
    return 1 if report["remote_error"] else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except WorktreeError as e:
        print(f"worktrees: {e}", file=sys.stderr)
        sys.exit(1)
