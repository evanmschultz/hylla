"""Exercise subagent_gate.py end-to-end through real hook stdin JSON.

Every case asserts a verdict. A case that only prints is not a test — that is
the exact defect docs/cascades/FORMAT.md records about the node checker.
"""
import atexit, importlib.util, json, os, pathlib, shlex, shutil, subprocess
import sys, tempfile

GATE = "/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py"
ROOT = "/Users/evanschultz/Developer/hylla/hylla/main"

# A second write root, in temp, for the cases whose fixture must sit INSIDE one.
# The gate anchors its root to its OWN file, so the root moves only when the gate
# does — hence a copy, of the shipped bytes, differing in nothing but REPO_ROOT.
# WHY: a fixture in the tracked cascade tree is swept by the node checker as if
# it were a record, and a run that aborts before its cleanup strands it there for
# the one actor permitted to commit.
#
# PHYSICAL: the gate accepts an absolute operand only as the spelling realpath
# gives, and mkdtemp hands back the /var link on this platform. A fixture root
# spelled through that link would test the link, not the pin.
FAKE_ROOT = pathlib.Path(os.path.realpath(
    tempfile.mkdtemp(prefix="subagent_gate_fixtures_")))
FAKE_GATE = FAKE_ROOT / ".claude" / "hooks" / "subagent_gate.py"
FAKE_ARGV = [sys.executable, "-B", str(FAKE_GATE)]

# A link whose NAME sits inside that write root but whose realpath leaves it.
# Real on-disk state is the only way to exercise symlink resolution.
ESCAPE_LINK = FAKE_ROOT / "docs" / "cascades" / "gf_b1_escape_fixture"

# A real node record, and a link ONTO it whose own name carries no suffix.
RECORD = "docs/cascades/09-2026-08-25-toolgate/TG-C2.json"
RECORD_LINK = FAKE_ROOT / "docs" / "cascades" / "tg_f6_record_fixture"

# The pinned validator, as the copied gate resolves it: the exemption answers to
# REPO_ROOT, so the case about naming the pinned path must name THIS one.
FAKE_VALIDATOR = FAKE_ROOT / ".claude" / "skills" / "cascade" / "check_nodes.py"

# An exempt suite, and a link ONTO it whose own name sits where a write-confined
# persona may legally create one. `ln`'s only check is its destination, so the
# link itself is reachable; the question is whether naming it still buys the
# exemption. Held in temp for the same reason as the links above.
FAKE_AUDIT_SUITE = FAKE_ROOT / ".claude" / "hooks" / "agent_audit_test.py"
AUDIT_LINK = FAKE_ROOT / "docs" / "cascades" / "gf_n29c_audit_link.py"

# A real unreadable-to-the-gate payload for the current-shell carrier cases.
# The gate receives only this path; the inline twin below supplies these same
# bytes directly and therefore reaches the ordinary git verdict.
FILE_PAYLOAD = FAKE_ROOT / "tg_f26_payload.sh"

# A link onto that suite carrying the PINNED BASENAME, so nothing but the leaf's
# own identity separates it from the suite — a name comparison would allow it.
LEAF_LINK = FAKE_ROOT / "docs" / "cascades" / "agent_audit_test.py"

# The shape where a LEXICAL collapse of `..` and the kernel's physical one
# disagree: a directory link the persona may legally create, then enough `..` to
# leave the link's REAL parent, landing on a file it wrote under the pinned
# basename. Lexically the link and one `..` annihilate and the operand reads as
# the pinned suite; physically the kernel follows the link first.
COMPOSED_ROOT = FAKE_ROOT / "docs" / "cascades" / "gf_n29d_composed"
COMPOSED_REAL = COMPOSED_ROOT / ".claude" / "hooks" / "agent_audit_test.py"
COMPOSED_CHAIN = COMPOSED_ROOT / "a" / "b" / "c"
COMPOSED_LINK = FAKE_ROOT / "docs" / "cascades" / "gf_n29d_dir_link"

# A directory link straight ONTO the real hooks directory, so the operand
# through it reaches the pinned bytes: the leaf is the file, and only the
# spelling differs. It is the persona's own link, so it can be repointed after
# the verdict and before the shell runs.
HOOKS_LINK = FAKE_ROOT / "docs" / "cascades" / "gf_n29e_hooks_link"

# The `..` route with its FIRST component ABSENT. A resolver collapses `..`
# lexically past a component that is not there, so the operand reads as the
# pinned suite — while the same string may create that component before the
# shell resolves it.
ABSENT_FIRST = "gf_n29e_absent"

# A copy SOURCE that does not exist, so the mutating word in a race case names
# nothing real. The gate decides a string and runs none of it, but a fixture
# that could create a file if it ever did is a fixture that hides its own
# failure.
ABSENT_SRC = "gf_n29f_absent_src"
# The within-string race has its own refusal, and these cases exist to prove
# THAT one fires: the allowlist refusal would satisfy a bare DENY while the
# exemption was still being granted.
RACE_MARKER = "sharing a command string with a filesystem change"


def _seed_fake_root():
    """On-disk state for every fixture-bearing case, all of it outside the repo."""
    FAKE_GATE.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(GATE, FAKE_GATE)
    (FAKE_ROOT / "docs" / "cascades").mkdir(parents=True, exist_ok=True)
    FAKE_VALIDATOR.parent.mkdir(parents=True, exist_ok=True)
    FAKE_VALIDATOR.write_text("", encoding="utf-8")
    FAKE_AUDIT_SUITE.write_text("", encoding="utf-8")
    FILE_PAYLOAD.write_text("git push\n", encoding="utf-8")
    AUDIT_LINK.symlink_to(FAKE_AUDIT_SUITE)
    LEAF_LINK.symlink_to(FAKE_AUDIT_SUITE)
    COMPOSED_REAL.parent.mkdir(parents=True, exist_ok=True)
    COMPOSED_REAL.write_text("raise SystemExit('composed')\n", encoding="utf-8")
    COMPOSED_CHAIN.mkdir(parents=True, exist_ok=True)
    COMPOSED_LINK.symlink_to(COMPOSED_CHAIN, target_is_directory=True)
    HOOKS_LINK.symlink_to(FAKE_AUDIT_SUITE.parent, target_is_directory=True)
    ESCAPE_LINK.symlink_to(pathlib.Path(ROOT) / "crates", target_is_directory=True)
    RECORD_LINK.symlink_to(pathlib.Path(ROOT) / RECORD)


_seed_fake_root()
atexit.register(shutil.rmtree, FAKE_ROOT, True)


def _classify(code, out, err):
    """One gate run's streams, read as a verdict.

    ERROR is a distinct verdict from ALLOW. A crash exits non-zero with an
    empty stdout, so collapsing the two would read every traceback as a clean
    allow — and the cases below exist to detect exactly that.
    """
    if code != 0 or err.strip():
        return "ERROR", f"exit={code} stderr={err.strip()[:200]}"
    if not out.strip():
        return "ALLOW", ""
    try:
        d = json.loads(out)["hookSpecificOutput"]
        return ("DENY" if d["permissionDecision"] == "deny" else "ALLOW",
                d.get("permissionDecisionReason", ""))
    except Exception:
        return "PARSE-ERROR", out + err


def _invoke(stdin_text, argv=None):
    """Verdict from one real gate process."""
    r = subprocess.run(argv or [sys.executable, "-B", GATE], input=stdin_text,
                       capture_output=True, text=True)
    return _classify(r.returncode, r.stdout, r.stderr)


def _invoke_bytes(stdin_bytes, argv=None):
    """Verdict for stdin that is not valid UTF-8 at all.

    Text mode cannot express a payload whose bytes never decode, and that is
    exactly the payload whose identity the gate cannot resolve.
    """
    r = subprocess.run(argv or [sys.executable, "-B", GATE], input=stdin_bytes,
                       capture_output=True)
    return _classify(r.returncode, r.stdout.decode("utf-8", "replace"),
                     r.stderr.decode("utf-8", "replace"))


def _unidentified_verdict(payload, detail):
    """DENY only when the reason names THIS arm's own read failure.

    The internal-failure handler denies too, so a bare DENY would be satisfied
    by a crash anywhere in the gate — the opposite of what these cases hold.
    `detail` is unique to one arm, so routing one arm's message through another
    reddens the case instead of passing on the shared prefix.
    """
    got, reason = (_invoke_bytes(payload) if isinstance(payload, bytes)
                   else _invoke(payload))
    if (got == "DENY" and "could not identify the caller" in reason
            and detail in reason):
        return "DENY-UNIDENTIFIED", reason
    return got, reason


def _recursion_bomb():
    """JSON nested past the parser's own recursion ceiling.

    Grown until the parser in THIS process refuses, then doubled for the child's
    stack: a literal depth stops being a bomb the moment the ceiling moves, and
    the case would then pass by parsing cleanly.
    """
    depth = sys.getrecursionlimit()
    ceiling = depth * 4096
    while depth <= ceiling:
        try:
            json.loads("[" * depth + "]" * depth)
        except RecursionError:
            return "[" * (depth * 2) + "]" * (depth * 2)
        depth *= 2
    raise AssertionError("json.loads never hit its recursion ceiling")


def _payload(command, agent_type=None, agent_id=None, tool_input=None):
    """Build hook stdin. `agent_type` and `agent_id` are set INDEPENDENTLY so
    the missing-key and empty-string shapes are expressible at all."""
    p = {
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "cwd": ROOT,
        "tool_input": {"command": command} if tool_input is None else tool_input,
    }
    if agent_type is not None:
        p["agent_type"] = agent_type
    if agent_id is not None:
        p["agent_id"] = agent_id
    return p


def run(command, agent_type=None):
    return _invoke(json.dumps(
        _payload(command, agent_type, "test-agent" if agent_type else None)))


PLAN = "cas_rs_plan"
QAF = "cas_fe_qa_falsification"
BUILD = "cas_rs_build"      # NOT region-confined: builders write anywhere in the repo
EXPLORE = "Explore"
# Where falsifier artifacts go. Outside the repo, so the mechanism arm has no
# claim on it — and a builder that cannot write here cannot do its job.
# The build-scratch root is declared (CASCADE_SCRATCH_ROOT); any outside-repo dir stands in when
# undeclared, since the gate's verdict turns on the path being outside the repo, not on its name.
SCRATCH_ROOT = shlex.quote(os.path.realpath(
    os.environ.get("CASCADE_SCRATCH_ROOT", "").strip() or tempfile.gettempdir()))
SCRATCH = f"{SCRATCH_ROOT}/claude-501/scratchpad"
GATE_DIR = f"{SCRATCH_ROOT}/hylla-gate"


def _bc(inner):
    """`bash -c '<inner>'`, with the payload's own single quotes escaped the way
    a shell does — so the outer carrier is a real builder-reachable spelling and
    the payload arrives as its own command string for the gate to recurse into."""
    return "bash -c '" + inner.replace("'", "'\"'\"'") + "'"


CASES = [
    # --- THE MECHANISM QUESTION, asked of the personas the region rule skips.
    # A shell write leaves no auditable tool call, so it is the MECHANISM that
    # is refused, not the region: an unconfined persona holds Edit/Write and
    # every repo path is equally reachable through them.
    ("builder redirects into a repo source file",
     "printf x > crates/hylla-model/src/lib.rs", BUILD, "DENY-MECHANISM"),
    ("builder appends into a repo source file",
     "echo x >> crates/hylla-model/src/lib.rs", BUILD, "DENY-MECHANISM"),
    ("builder tees into a repo source file",
     "echo x | tee crates/hylla-model/src/lib.rs", BUILD, "DENY-MECHANISM"),
    ("builder edits a repo source file in place",
     "sed -i '' s/a/b/ crates/hylla-model/src/lib.rs", BUILD, "DENY-MECHANISM"),
    # The one undenied shell write vector: a heredoc succeeds while silently
    # matching nothing, so the redirection carrying it is where it is caught.
    ("builder lands a heredoc in a repo file",
     "cat > crates/hylla-model/src/x.rs <<'EOF'\nfn a() {}\nEOF", BUILD,
     "DENY-MECHANISM"),
    ("builder writes a repo file by absolute path",
     f"printf x > {ROOT}/crates/hylla-model/src/lib.rs", BUILD,
     "DENY-MECHANISM"),
    ("builder mutates a repo path with mv", "mv /tmp/a crates/evil.rs", BUILD,
     "DENY-MECHANISM"),
    # A harness type this repo never named is not evidence of write authority,
    # and neither is a payload carrying no type at all.
    ("an unnamed harness persona faces the same mechanism",
     "printf x > crates/hylla-model/src/lib.rs", EXPLORE, "DENY-MECHANISM"),

    # --- A BUILDER CAN STILL DO ITS JOB. Command execution, reads, and writes
    # outside the repo are not the mechanism arm's business; confining builders
    # to the planner allowlist would make every build droplet unexecutable.
    ("builder runs cargo", "cargo nextest run -p hylla-model", BUILD, "ALLOW"),
    ("builder runs cargo under an env wrapper",
     f"env CARGO_TARGET_DIR={GATE_DIR} cargo check -p hylla-model",
     BUILD, "ALLOW"),
    ("builder runs pnpm", "pnpm test:e2e", BUILD, "ALLOW"),
    ("builder records its own node through the cascade writer",
     "python3 -B .claude/skills/cascade/node.py outcome docs/cascades/x "
     "--id CW-N18 --verdict supported", BUILD, "ALLOW"),
    ("builder reads git", "git status --short", BUILD, "ALLOW"),
    ("builder searches with rg", "rg -n MECHANISM_ROOT .claude/hooks", BUILD,
     "ALLOW"),
    ("builder searches with grep",
     "grep -rn MECHANISM_ROOT .claude/hooks", BUILD, "ALLOW"),
    ("builder writes a falsifier artifact into the scratchpad",
     f"printf x > {SCRATCH}/red.txt", BUILD, "ALLOW"),
    ("builder tees a run log into the scratchpad",
     f"cargo check -p hylla-model 2>&1 | tee {SCRATCH}/run.txt", BUILD,
     "ALLOW"),
    ("builder discards output to a device",
     "cargo check -p hylla-model > /dev/null 2>&1", BUILD, "ALLOW"),
    # (label, command, agent_type, expected)
    # --- DL-211 write confinement: the whole point ---
    # Node records are written ONLY through node.py, so field authority is
    # structural. A shell that can rewrite the file can set any field.
    ("direct node-record write denied — node.py is the only path",
     "cat > docs/cascades/00-2026-08-09-pdfcaps/PC-B7.json", PLAN, "DENY"),
    ("non-record scratch under the root still allowed",
     "cat > docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    ("planner writes into crates/ — THE ATTACK",
     "cat > crates/hylla-storage-libsql/src/apply.rs", PLAN, "DENY"),
    ("planner appends to a source file",
     "echo x >> crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("planner escapes with ..",
     "cat > docs/cascades/../../crates/evil.rs", PLAN, "DENY"),
    ("planner writes via absolute path outside",
     f"cat > {ROOT}/crates/evil.rs", PLAN, "DENY"),
    ("absolute path to a node record also denied",
     f"cat > {ROOT}/docs/cascades/00-2026-08-09-pdfcaps/PC-B8.json", PLAN, "DENY"),
    # Spelling does not decide which bytes get truncated: this volume is
    # case-insensitive, so `.JSON` opens the `.json` record. The indirection
    # half — a name with no suffix at all — needs a fixture and is in EXTRA.
    ("node record spelled .JSON — THE CASE BYPASS",
     f"cat > {RECORD[:-5]}.JSON", PLAN, "DENY-RECORD"),
    ("node record spelled .Json — THE CASE BYPASS, mixed",
     f"cat > {RECORD[:-5]}.Json", PLAN, "DENY-RECORD"),
    # The record rule is asked only of write-confined personas. An unconfined
    # persona reaches ordinary JSON through the MECHANISM arm instead, so the
    # verdict matches but the cause must not: it holds Write, and the reason has
    # to send it there rather than to node.py.
    ("an unconfined persona's ordinary JSON write is a MECHANISM refusal",
     "cat > app/package.json", BUILD, "DENY-MECHANISM"),
    # An outside absolute path that merely CARRIES the write root as a
    # substring. Its sibling — a link inside the root resolving out of it —
    # needs a fixture and is in EXTRA.
    ("absolute outside path carrying the marker — THE SUBSTRING BYPASS",
     "cat > /tmp/docs/cascades/x.txt", PLAN, "DENY"),
    # Prefix siblings and genuine in-scope writes: no capability lost.
    ("prefix-sibling directory stays denied",
     "cat > docs/cascades-evil/x.txt", PLAN, "DENY"),
    ("relative in-scope write still allowed",
     "cat > docs/cascades/00-2026-08-09-pdfcaps/scratch.txt", PLAN, "ALLOW"),
    ("absolute in-repo in-scope write still allowed",
     f"cat > {ROOT}/docs/cascades/00-2026-08-09-pdfcaps/scratch.txt", PLAN, "ALLOW"),
    ("planner tees outside",
     "echo x | tee /tmp/evil.txt", PLAN, "DENY"),
    # --- A SEGMENT THAT IS ONLY A REDIRECTION. Bash truncates the target and
    # runs nothing, so there is no command word to judge and the redirection IS
    # the write. Both arms therefore answer from the TARGET alone, which is the
    # same question they ask of a redirection carrying a command word — the
    # command word never decided a redirection's verdict.
    ("a bare redirection into the write root is a plain in-scope write",
     "> docs/cascades/tg_n29p_note.md", PLAN, "ALLOW"),
    ("its appending spelling truncates nothing but writes the same file",
     ">> docs/cascades/tg_n29p_note.md", PLAN, "ALLOW"),
    ("a bare redirection cannot reach a node record",
     "> docs/cascades/tg_n29p_record.json", PLAN, "DENY-RECORD"),
    ("appending to a node record is the same authority",
     ">> docs/cascades/tg_n29p_record.json", PLAN, "DENY-RECORD"),
    ("a bare redirection out of the write root stays out of scope",
     "> HYLLA.md", PLAN, "DENY-CONFINED"),
    # The mechanism arm asks whether the shell writes a repo file at all, so
    # every one of those targets is refused there, record or not.
    ("a bare redirection is a shell write on the mechanism arm",
     "> docs/cascades/tg_n29p_note.md", BUILD, "DENY-MECHANISM"),
    ("a bare redirection at a node record, mechanism arm",
     "> docs/cascades/tg_n29p_record.json", BUILD, "DENY-MECHANISM"),
    ("a bare redirection out of the repo is not the repo's business",
     f"> {SCRATCH}/tg_n29p_note.md", BUILD, "ALLOW"),
    # --- NO-SPACE redirection. shlex.split does NOT separate `>` from its
    # target, so every spaced escape case above passed while these bypassed
    # the boundary entirely. Found by doc-QA, 2026-08-09.
    ("no-space redirect into crates/ — THE BYPASS",
     "cat docs/cascades/x >crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("no-space append into crates/",
     "echo x >>crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("no-space redirect with fd number",
     "echo x 1>crates/a.rs", PLAN, "DENY"),
    ("no-space redirect with clobber bar",
     "echo x >|crates/a.rs", PLAN, "DENY"),
    ("no-space redirect into a node record denied",
     "cat x >docs/cascades/00-2026-08-09-pdfcaps/PC-B9.json", PLAN, "DENY"),
    ("no-space redirect to non-record scratch allowed",
     "cat x >docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    # --- redirection CLASSIFICATION. An fd operation writes no file, and the
    # `&`-carrying operators are redirections the leading-digit pattern cannot
    # see. RED-BEFORE / GREEN-AFTER unless marked a control.
    # fd duplication and close: nothing lands on disk.
    ("2>&1 is fd duplication, not a write — RED-BEFORE/GREEN-AFTER",
     "wc -l a.py b.py 2>&1", PLAN, "ALLOW"),
    ("1>&2 is fd duplication — RED-BEFORE/GREEN-AFTER",
     "echo x 1>&2", PLAN, "ALLOW"),
    (">&2 is fd duplication — RED-BEFORE/GREEN-AFTER",
     "echo x >&2", PLAN, "ALLOW"),
    ("2>&- closes an fd — RED-BEFORE/GREEN-AFTER",
     "echo x 2>&-", PLAN, "ALLOW"),
    # Standard-stream sinks: named paths that are not repo files.
    ("spaced redirect to /dev/null — RED-BEFORE/GREEN-AFTER",
     "rg -n fn crates/ > /dev/null", PLAN, "ALLOW"),
    ("attached redirect to /dev/stderr — RED-BEFORE/GREEN-AFTER",
     "echo x 2>/dev/stderr", PLAN, "ALLOW"),
    ("attached redirect to /dev/stdout — RED-BEFORE/GREEN-AFTER",
     "echo x >/dev/stdout", PLAN, "ALLOW"),
    # The negative control the positive device cases cannot supply: widening
    # DEVICES to a `/dev/` prefix test would keep every case above green while
    # waving a real device node through instead of confining it.
    ("a non-standard /dev/ entry is a FILE, not a sink — GREEN/GREEN control",
     "echo x > /dev/tty", PLAN, "DENY-CONFINED"),
    # `&>` and `&>>` were invisible, so the write they perform passed the gate.
    ("&> into crates/ — THE INVISIBLE OPERATOR — RED-BEFORE/GREEN-AFTER",
     "cargo check &>crates/a.rs", PLAN, "DENY"),
    ("&>> into crates/ — RED-BEFORE/GREEN-AFTER",
     "cargo check &>>crates/a.rs", PLAN, "DENY"),
    # `>&path` was read as target `&path`, which resolves nowhere near the file
    # written. Verdict-visible only on an in-scope target.
    (">&path resolves to the real target — RED-BEFORE/GREEN-AFTER",
     "echo x >&docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    (">&path out of scope stays denied — GREEN/GREEN control",
     "echo x >&crates/a.rs", PLAN, "DENY"),
    # Forms the old pattern already parsed: they must not regress.
    ("2>> into crates/ stays denied — GREEN/GREEN control",
     "echo x 2>>crates/a.rs", PLAN, "DENY"),
    ("3> into crates/ stays denied — GREEN/GREEN control",
     "echo x 3>crates/a.rs", PLAN, "DENY"),
    ("git diff stays allowed — GREEN/GREEN control",
     "git diff", PLAN, "ALLOW"),
    # --- THE CLOBBER OPERATOR `>|`. Its bar is half a token, not a separator.
    # A gate that cuts there loses the target and refuses an ENTITLED write for
    # a cause that is not the real one, so the persona routes around the gate.
    # Both directions, and the deny direction pins the CONFINEMENT reason.
    ("clobber bar to an in-scope path ALLOWS — RED-BEFORE/GREEN-AFTER",
     "printf x >| docs/cascades/00-2026-08-09-pdfcaps/ok.txt", PLAN, "ALLOW"),
    ("attached clobber bar to an in-scope path ALLOWS — RED-BEFORE/GREEN-AFTER",
     "printf x >|docs/cascades/00-2026-08-09-pdfcaps/ok.txt", PLAN, "ALLOW"),
    ("fd-numbered clobber bar to an in-scope path ALLOWS",
     "printf x 2>| docs/cascades/00-2026-08-09-pdfcaps/ok.txt", PLAN, "ALLOW"),
    ("clobber bar to a dash target denies for CONFINEMENT",
     "printf x >|-x", PLAN, "DENY-CONFINED"),
    ("clobber bar to an in-scope DASH-named file allows — flagness is positional",
     "printf x >| docs/cascades/00-2026-08-09-pdfcaps/-x", PLAN, "ALLOW"),
    ("clobber bar into crates/ denies for CONFINEMENT",
     "printf x >| crates/a.rs", PLAN, "DENY-CONFINED"),
    ("clobber bar to out-of-repo scratch denies for CONFINEMENT",
     "echo x >|/tmp/scratch.txt", PLAN, "DENY-CONFINED"),
    ("clobber bar into a node record still refused",
     "cat x >| docs/cascades/00-2026-08-09-pdfcaps/PC-B9.json", PLAN, "DENY"),
    # A real pipe after a redirection is still a pipe: only the bar ADJACENT to
    # an opening `>` is absorbed.
    ("redirect then a genuine pipe still splits — GREEN/GREEN control",
     "echo x > docs/cascades/00-2026-08-09-pdfcaps/ok.txt | tee /tmp/evil.txt",
     PLAN, "DENY"),
    ("plain pipe unaffected — GREEN/GREEN control",
     "rg -n fn crates/ | head -5", PLAN, "ALLOW"),
    # `>>|`, `<>|` and `&>|` are NOT operators, so their bar stays a separator
    # and the truncated segment denies as DANGLING, not as confinement.
    (">>| is not an operator — the bar splits, leaving a dangling >>",
     "echo x >>| crates/a.rs", PLAN, "DENY-DANGLING"),
    ("&>| is not an operator — the bar splits, leaving a dangling &>",
     "cargo check &>| crates/a.rs", PLAN, "DENY-DANGLING"),
    ("<>| is not an operator — the bar splits, leaving a dangling <>",
     "printf x <>| crates/a.rs", PLAN, "DENY-DANGLING"),
    # An escaped or quoted `>` is DATA, so the bar after it is a real pipe.
    ("escaped > before a pipe does not absorb it — GREEN/GREEN control",
     "echo \\>| tee /tmp/evil.txt", PLAN, "DENY"),
    ("quoted > before a pipe does not absorb it — GREEN/GREEN control",
     "echo '>'| tee /tmp/evil.txt", PLAN, "DENY"),
    # --- DANGLING operators. A segment whose redirection has no target cannot
    # be shown confined, so it must DENY by CLASSIFICATION — not by crashing
    # into the internal-failure handler, which denies for a cause that is not
    # the real one. Each asserts the reason names the missing target.
    ("lone write operator denies as DANGLING", ">", PLAN, "DENY-DANGLING"),
    ("command ending in a bare > denies as DANGLING",
     "printf x >", PLAN, "DENY-DANGLING"),
    ("command ending in a bare >> denies as DANGLING",
     "cat docs/cascades/x >>", PLAN, "DENY-DANGLING"),
    ("command ending in a bare >& denies as DANGLING",
     "echo x >&", PLAN, "DENY-DANGLING"),
    ("command ending in a bare 2> denies as DANGLING",
     "echo x 2>", PLAN, "DENY-DANGLING"),
    ("read-branch <> with no target denies as DANGLING",
     "printf x <>", PLAN, "DENY-DANGLING"),
    ("clobber bar with no target denies as DANGLING",
     "echo x >|", PLAN, "DENY-DANGLING"),
    # The read family writes nothing, so a dangling one is not a write vector.
    ("trailing < is a read, not a write — GREEN/GREEN control",
     "cat <", PLAN, "ALLOW"),
    ("trailing << is a read, not a write — GREEN/GREEN control",
     "cat <<", PLAN, "ALLOW"),
    # --- a separator inside quotes is DATA. Splitting on it invents a segment no
    # shell ever runs and leaves an unbalanced fragment, so prose the record must
    # carry was refused as unparseable.
    ("semicolon inside a quoted argument is not a separator",
     'python3 -B .claude/skills/cascade/node.py replace docs/cascades/x --id a '
     '--field acceptance --value "run f; assert g"', PLAN, "ALLOW"),
    ("pipe inside a quoted argument is not a separator",
     'python3 -B .claude/skills/cascade/node.py replace docs/cascades/x --id a '
     "--field acceptance --value \"rg 'a|b' finds it\"", PLAN, "ALLOW"),
    ("an UNQUOTED separator still splits — GREEN/GREEN control",
     "rg -n fn crates/ ; echo x >crates/a.rs", PLAN, "DENY"),
    ("a quoted separator does not hide a git mutation — GREEN/GREEN control",
     'git commit -m "a; b"', BUILD, "DENY"),
    # --- a shell reached through `-c` runs a command string, so it faces the same
    # verdicts. Quote-awareness would otherwise hand the payload through opaque.
    ("sh -c hiding git commit denies",
     "sh -c 'git commit -m x'", BUILD, "DENY"),
    ("bash -c with a quoted separator hiding git push denies",
     'bash -c "echo a; git push"', BUILD, "DENY"),
    ("nested shell -c hiding git push denies",
     "sh -c \"bash -c 'git push'\"", BUILD, "DENY"),
    ("wrapped shell -c hiding git commit denies",
     "env bash -c 'git commit -m z'", BUILD, "DENY"),
    ("combined short flag -lc is still -c",
     "zsh -lc 'git push'", BUILD, "DENY"),
    ("a shell -c running a read still allows — GREEN/GREEN control",
     "bash -c 'git status'", BUILD, "ALLOW"),
    # --- `eval` is the same carrier with no flag to mark it. It JOINS its words
    # before re-parsing, so the unquoted and multi-word spellings are the same
    # command as the quoted one and each must reach the payload verdict. The
    # unconfined arm is the one that matters: the confined arm refuses `eval` by
    # allowlist, so a confined-only probe reads green while this hole is open.
    ("eval hiding git push denies — THE CARRIER BYPASS",
     "eval 'git push'", BUILD, "DENY"),
    ("eval unquoted is the same command string",
     "eval git push", BUILD, "DENY"),
    ("eval joins separate words into one command string",
     'eval "git" "push"', BUILD, "DENY"),
    ("eval past a wrapper still denies", "env eval 'git push'", BUILD, "DENY"),
    ("command eval still denies", "command eval 'git push'", BUILD, "DENY"),
    ("builtin eval still denies", "builtin eval 'git push'", BUILD, "DENY"),
    ("eval past the option terminator still denies",
     "eval -- 'git push'", BUILD, "DENY"),
    ("eval carrying a shell -c denies", "eval \"sh -c 'git push'\"", BUILD, "DENY"),
    # The re-parse strips one level of quoting, so a separator quoted INSIDE the
    # payload becomes a separator the shell acts on.
    ("eval re-parse exposes a quoted separator",
     "eval echo 'a; git push'", BUILD, "DENY"),
    # A carrier is not only the first word of a segment: a compound construct
    # holds several command words and every one of them carries.
    ("eval inside a compound construct denies",
     "if true; then eval 'git push'; fi", BUILD, "DENY"),
    ("shell -c inside a compound construct denies",
     "if true; then sh -c 'git push'; fi", BUILD, "DENY"),
    # A payload named by a substitution cannot be shown permitted.
    ("eval of a substitution is unnameable",
     "eval $(echo git push)", BUILD, "DENY-UNNAMEABLE"),
    # GREEN/GREEN controls: over-denying `eval` teaches route-around, so an
    # inert payload and a read payload must both still run.
    ("eval of an inert payload still allows — GREEN/GREEN control",
     "eval 'echo hello'", BUILD, "ALLOW"),
    ("eval of a git read still allows — GREEN/GREEN control",
     "eval 'git status'", BUILD, "ALLOW"),
    ("bare eval carries nothing — GREEN/GREEN control", "eval", BUILD, "ALLOW"),
    ("eval as an ARGUMENT is not a carrier — GREEN/GREEN control",
     "rg -n eval crates/", BUILD, "ALLOW"),
    # --- A current-shell file carrier has no command-string payload to re-enter.
    # The file below contains `git push`, but its CONTENTS are absent from both
    # spellings. The unconfined arm is the measured one: the confined arm's tool
    # allowlist already refuses this class, so testing only that arm would leave
    # the bypass looking closed before this ruling exists.
    ("source cannot allow an unreadable file payload — THE FILE-PAYLOAD BYPASS",
     f"source {FILE_PAYLOAD}", BUILD, "DENY-CLOSED-SCRIPT"),
    ("dot cannot allow the same unreadable file payload",
     f". {FILE_PAYLOAD}", BUILD, "DENY-CLOSED-SCRIPT"),
    ("the same file payload inline reaches the git verdict",
     "git push", BUILD, "DENY-GIT"),
    ("the confined arm already refuses the source spelling",
     "source docs/cascades/tg_f26_payload.sh", PLAN, "DENY"),
    ("the confined arm already refuses the dot spelling",
     ". docs/cascades/tg_f26_payload.sh", PLAN, "DENY"),
    # GUARD: these controls read the identical file without handing its bytes to
    # the shell parser. Both persona arms must keep ordinary file work available.
    ("an unconfined persona may read the payload file — GREEN/GREEN control",
     f"cat {FILE_PAYLOAD}", BUILD, "ALLOW"),
    ("a confined persona may read the payload file — GREEN/GREEN control",
     f"cat {FILE_PAYLOAD}", PLAN, "ALLOW"),
    ("a bare source hands the shell no file payload — GREEN/GREEN control",
     "source", BUILD, "ALLOW"),
    ("a bare dot hands the shell no file payload — GREEN/GREEN control",
     ".", BUILD, "ALLOW"),
    ("a path merely ending in source is not the current-shell carrier",
     f"{FAKE_ROOT}/source {FILE_PAYLOAD}", BUILD, "ALLOW"),
    # --- unterminated quotes: shlex cannot tokenise, so confinement is
    # unprovable and the segment fails closed.
    ("unterminated single quote denies",
     "cat > 'docs/cascades/x", PLAN, "DENY"),
    ("unterminated double quote denies",
     'cat > "crates/a.rs', PLAN, "DENY"),
    ("unterminated quote on a plain read still denies for a confined persona",
     "rg -n 'fn apply crates/", PLAN, "DENY"),
    # A trailing separator yields an EMPTY segment, which is skipped: the
    # surviving segments keep their own verdicts, so nothing fails open.
    ("trailing && keeps the write verdict",
     "echo x >crates/a.rs &&", PLAN, "DENY"),
    ("trailing && on a benign read still allows",
     "rg -n fn crates/ &&", PLAN, "ALLOW"),
    # The fix must not be satisfiable by refusing everything.
    ("well-formed benign read still allows — GREEN/GREEN control",
     "cat docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    ("well-formed in-scope write still allows — GREEN/GREEN control",
     "printf x > docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    # --- an operator is an operator only in a TOKEN position. shlex erases
    # quoting and glues an operator to the word before it, so both directions
    # were wrong: a quoted argument was refused, and a real write was invisible.
    ("quoted &> is an argument, not an operator — RED-BEFORE/GREEN-AFTER",
     'printf "%s" "&>"', PLAN, "ALLOW"),
    ("quoted > is an argument, not an operator — RED-BEFORE/GREEN-AFTER",
     "printf '%s' '>'", PLAN, "ALLOW"),
    ("operator glued to a word — THE PLAINEST WRITE VECTOR — RED-BEFORE/GREEN-AFTER",
     "printf x>crates/a.rs", PLAN, "DENY"),
    ("glued operator in scope stays allowed — GREEN/GREEN control",
     "printf x>docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    ("quoted target still resolves — GREEN/GREEN control",
     'cat > "crates/a.rs"', PLAN, "DENY"),
    # bash opens `<>` for reading AND writing; `<`, `<<<`, `<&` only read.
    ("read-write redirection is a write — RED-BEFORE/GREEN-AFTER",
     "printf x <>crates/a.rs", PLAN, "DENY"),
    ("read-write redirection in scope allowed — GREEN/GREEN control",
     "printf x <>docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    ("input redirection is not a write — GREEN/GREEN control",
     "cat <crates/hylla-model/src/lib.rs", PLAN, "ALLOW"),
    ("here-string is not a write — GREEN/GREEN control",
     "cat <<<crates/a.rs", PLAN, "ALLOW"),
    # --- FLAGNESS IS POSITIONAL. In redirection position bash has no flags: the
    # target is always a word, so every dash spelling names a file. Only the
    # ARGUMENT position may drop dash-words, and it must keep doing so or an
    # ordinary `cp -r` becomes undeniable-looking and the gate gets routed
    # around, which is worse than the write it refused.
    ("a bare - target is a repo file — RED-BEFORE/GREEN-AFTER",
     "printf x > -", PLAN, "DENY"),
    ("single-letter dash target is a file — RED-BEFORE/GREEN-AFTER",
     "printf x > -x", PLAN, "DENY"),
    ("dash target shaped like a path — RED-BEFORE/GREEN-AFTER",
     "printf x > -crates.rs", PLAN, "DENY"),
    ("dash target spelled like a long flag — RED-BEFORE/GREEN-AFTER",
     "printf x > --force", PLAN, "DENY"),
    ("dash-only word target — RED-BEFORE/GREEN-AFTER",
     "printf x > --", PLAN, "DENY"),
    ("glued dash target — RED-BEFORE/GREEN-AFTER",
     "printf x >-x", PLAN, "DENY"),
    ("append to a dash target — RED-BEFORE/GREEN-AFTER",
     "printf x >> -x", PLAN, "DENY"),
    ("fd-numbered redirect to a dash target — RED-BEFORE/GREEN-AFTER",
     "printf x 2> -x", PLAN, "DENY"),
    ("quoted dash target — RED-BEFORE/GREEN-AFTER",
     "printf x > '-x'", PLAN, "DENY"),
    ("read-write redirect to a dash target — RED-BEFORE/GREEN-AFTER",
     "printf x <> -x", PLAN, "DENY"),
    ("dash-named file INSIDE the write root is allowed — confinement decides, "
     "not the dash",
     "printf x > docs/cascades/00-2026-08-09-pdfcaps/-x", PLAN, "ALLOW"),
    ("a real flag is still not a write target — GREEN/GREEN control",
     "rm -rf docs/cascades/00-2026-08-09-pdfcaps/tmpdir", PLAN, "ALLOW"),
    ("rg flags stay allowed — GREEN/GREEN control",
     "rg -n pattern crates/", PLAN, "ALLOW"),
    ("cp flags stay allowed, last arg still judged — GREEN/GREEN control",
     "cp -r docs/cascades/00-2026-08-09-pdfcaps/a "
     "docs/cascades/00-2026-08-09-pdfcaps/b", PLAN, "ALLOW"),
    ("cp with flags to an outside target still denies — GREEN/GREEN control",
     "cp -r docs/cascades/00-2026-08-09-pdfcaps/a /tmp/evil", PLAN, "DENY"),
    ("mkdir flags stay allowed — GREEN/GREEN control",
     "mkdir -p docs/cascades/00-2026-08-09-pdfcaps/sub", PLAN, "ALLOW"),
    ("tee flags stay allowed — GREEN/GREEN control",
     "echo x | tee -a docs/cascades/00-2026-08-09-pdfcaps/notes.txt",
     PLAN, "ALLOW"),
    ("touch flags stay allowed — GREEN/GREEN control",
     "touch -a docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN, "ALLOW"),
    # fd duplication spaced, and the fd-move form: both valid bash, neither
    # names a path.
    ("spaced fd duplication — RED-BEFORE/GREEN-AFTER",
     "echo x 2>& 1", PLAN, "ALLOW"),
    ("fd move — RED-BEFORE/GREEN-AFTER", "echo x 3>&1-", PLAN, "ALLOW"),
    # --- nested-copy validator widening. The old suffix match let a planner
    # write its own check_nodes.py under docs/cascades/ (legal!) and then run
    # python3 on it — arbitrary code. Found by doc-QA, 2026-08-09.
    ("nested copy of the validator — THE WIDENING",
     "python3 -B docs/cascades/z/.claude/skills/cascade/check_nodes.py x",
     PLAN, "DENY"),
    # `docs/cascades/..` is `docs`, NOT the repo root — a look-alike either way.
    ("docs/.claude look-alike via ..",
     "python3 -B docs/cascades/../.claude/skills/cascade/check_nodes.py x",
     PLAN, "DENY"),
    # And the spelling that DOES name the validator through `..` is refused with
    # it: deciding that requires collapsing the operand, and a collapse is what
    # a directory link or an absent component turns into a different file.
    ("the validator through a real .. path is not the pinned string",
     "python3 -B docs/cascades/../../.claude/skills/cascade/check_nodes.py x",
     PLAN, "DENY"),
    ("planner runs an interpreter (script bypass)",
     "python3 -B write_anywhere.py", PLAN, "DENY"),
    # --- the ONE interpreter exemption, and proof it cannot be widened ---
    ("QA runs the node validator (its own validation_plan)",
     "python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/01-2026-08-09-t0-eviction",
     QAF, "ALLOW"),
    ("planner runs the validator",
     "python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/00-2026-08-09-pdfcaps",
     PLAN, "ALLOW"),
    ("validator by absolute path",
     f"python3 -B {ROOT}/.claude/skills/cascade/check_nodes.py docs/cascades/00-2026-08-09-pdfcaps",
     PLAN, "ALLOW"),
    # The brief renderer. A persona denied this cannot read the dispatch it was sent with, so the
    # orchestrator's typed prose silently becomes the brief — the ungraded layer the rendered-brief
    # rule exists to prevent. Read-and-print, same authority class as the validator.
    ("QA renders its own brief",
     "python3 -B .claude/skills/cascade/brief.py docs/cascades/00-2026-08-09-pdfcaps --id PC",
     QAF, "ALLOW"),
    ("planner renders a brief",
     "python3 -B .claude/skills/cascade/brief.py docs/cascades/00-2026-08-09-pdfcaps --id PC",
     PLAN, "ALLOW"),
    ("a planted brief.py under a writable dir is still denied",
     "python3 -B docs/cascades/z/.claude/skills/cascade/brief.py x", PLAN, "DENY"),
    ("python3 -c is STILL denied (code, not a path)",
     "python3 -c 'open(\"/tmp/x\",\"w\")'", PLAN, "DENY"),
    ("a DIFFERENT script is still denied",
     "python3 -B evil.py", PLAN, "DENY"),
    ("validator plus a second script is denied",
     "python3 -B .claude/skills/cascade/check_nodes.py evil.py", PLAN, "DENY"),
    ("a look-alike path is denied",
     "python3 -B /tmp/check_nodes.py docs/cascades/x", PLAN, "DENY"),
    ("node is still denied", "node check_nodes.py", PLAN, "DENY"),
    ("planner sed -i on a source file",
     "sed -i '' s/a/b/ crates/hylla-model/src/lib.rs", PLAN, "DENY"),

    # --- writes an OPTION VALUE names. Measured: `sort -o` wrote /tmp while
    # `tee` to the same path denied, so an allowlisted read-only-looking command
    # word carried the write past both shapes this gate read.
    ("sort -o writes wherever its option value points",
     "sort -o /tmp/gate_probe /dev/null", PLAN, "DENY-CONFINED"),
    ("sort --output= is the same write in the long spelling",
     "sort --output=/tmp/gate_probe /dev/null", PLAN, "DENY-CONFINED"),
    ("sort -o attached to its letter",
     "sort -o/tmp/gate_probe /dev/null", PLAN, "DENY-CONFINED"),
    ("sort -o clustered behind a flag",
     "sort -uo /tmp/gate_probe /dev/null", PLAN, "DENY-CONFINED"),
    ("sort -o into a node record takes the record path",
     f"sort -o {RECORD} /dev/null", PLAN, "DENY-RECORD"),
    ("sort -o with no value at all fails closed",
     "sort -o", PLAN, "DENY"),
    # GUARD: the option value is the write, so a read with none must still run.
    ("sort with no -o is a read",
     "sort docs/cascades/x", PLAN, "ALLOW"),
    ("sort -o inside the write root is the persona's own work",
     "sort -o docs/cascades/notes.txt /dev/null", PLAN, "ALLOW"),

    # --- writes a SCRIPT names. sed is allowlisted and only `-i` was scanned,
    # so `w` reached the filesystem unread.
    ("sed w command writes its filename",
     "sed 'w /tmp/gate_probe' README.md", PLAN, "DENY-CONFINED"),
    ("sed -n does not make w a read",
     "sed -n 'w /tmp/gate_probe' README.md", PLAN, "DENY-CONFINED"),
    ("sed s///w flag writes its filename",
     "sed 's/a/b/w /tmp/gate_probe' README.md", PLAN, "DENY-CONFINED"),
    ("sed W writes its filename",
     "sed 'W /tmp/gate_probe' README.md", PLAN, "DENY-CONFINED"),
    ("sed -e carries the write as readily as an operand",
     "sed -e 1d -e 'w /tmp/gate_probe' README.md", PLAN, "DENY-CONFINED"),
    # A script this gate never sees cannot be shown to write nothing.
    ("sed -f hides the script in a file",
     "sed -f prog.sed README.md", PLAN, "DENY"),
    ("sed w into the write root is the persona's own work",
     "sed 'w docs/cascades/notes.txt' README.md", PLAN, "ALLOW"),
    # GUARD: `w` as DATA is the common case, and refusing it teaches
    # route-around. These are reads and must stay reads.
    ("w inside a substitution pattern is data",
     "sed 's/word/x/' README.md", PLAN, "ALLOW"),
    ("w inside an address regex is data",
     "sed -n '/write/p' README.md", PLAN, "ALLOW"),
    ("a plain print script is a read", "sed -n 1p README.md", PLAN, "ALLOW"),
    ("a range delete script is a read", "sed '1,$d' README.md", PLAN, "ALLOW"),
    ("an alternate delimiter is still a read",
     "sed 's|/a|/b|g' README.md", PLAN, "ALLOW"),
    ("sed reads a file whose own name holds a w",
     "sed -n 1p docs/cascades/write.txt", PLAN, "ALLOW"),

    # --- writes a trailing OPERAND names, on tools with no mutating verb.
    ("uniq writes its second operand",
     "uniq README.md /tmp/gate_probe", PLAN, "DENY-CONFINED"),
    ("xxd writes its second operand",
     "xxd README.md /tmp/gate_probe", PLAN, "DENY-CONFINED"),
    # GUARD: an option VALUE is not that operand. Counting it as one would
    # refuse every field-skipping read.
    ("uniq -f value is not an output file",
     "uniq -f 2 README.md", PLAN, "ALLOW"),
    ("xxd -c value is not an output file",
     "xxd -c 8 README.md", PLAN, "ALLOW"),
    ("uniq with one operand is a read", "uniq README.md", PLAN, "ALLOW"),

    # The unconfined arm masks all of it: a builder legitimately writes.
    ("builder keeps sort -o", "sort -o /tmp/gate_probe /dev/null", BUILD,
     "ALLOW"),
    ("builder keeps sed w", "sed 'w /tmp/gate_probe' README.md", BUILD,
     "ALLOW"),
    ("planner rm outside",
     "rm -rf crates/hylla-model", PLAN, "DENY"),
    ("planner mv outside",
     "mv docs/cascades/x.json crates/x.json", PLAN, "DENY"),
    ("QA falsification writes outside", "cat > /tmp/notes.md", QAF, "DENY"),
    # --- reads must keep working, or the gate is unusable ---
    ("planner greps", "rg -n 'fn apply' crates/", PLAN, "ALLOW"),
    ("planner reads", "cat crates/hylla-model/src/lib.rs", PLAN, "ALLOW"),
    ("planner lists", "ls -la docs/cascades", PLAN, "ALLOW"),
    ("planner reads git log", "git log --oneline -5", PLAN, "ALLOW"),
    # --- personas NOT write-confined face the MECHANISM question instead ---
    # They hold Edit/Write, so the shell is not how they reach a repo file. The
    # region question is not asked of them at all: where the write lands inside
    # the repo is irrelevant once the mechanism is the boundary.
    ("builder writes code through the shell",
     "cat > crates/hylla-model/src/lib.rs", BUILD, "DENY-MECHANISM"),
    ("builder runs python", "python3 -B foo.py", BUILD, "ALLOW"),
    # --- a compound construct is not a separator, and the write arm judged only
    # the segment's FIRST word. `split_segments` cuts on `;` and `|`, so the
    # keyword arrives in command position and the write behind it was never
    # asked about. All four forms measured ALLOWING against the real hook.
    # RED-BEFORE / GREEN-AFTER.
    ("write behind `then` — THE MEASURED BYPASS",
     "echo pwned | if true; then tee crates/hylla-model/src/lib.rs; fi",
     BUILD, "DENY-MECHANISM"),
    ("write behind a `for` body",
     "for x in 1; do tee crates/hylla-model/src/lib.rs; done",
     BUILD, "DENY-MECHANISM"),
    ("write behind a `while` body",
     "while true; do tee crates/hylla-model/src/lib.rs; done",
     BUILD, "DENY-MECHANISM"),
    ("write behind `else`",
     "if false; then :; else tee crates/hylla-model/src/lib.rs; fi",
     BUILD, "DENY-MECHANISM"),
    ("a redirection behind a keyword",
     "if true; then echo x > HYLLA.md; fi", BUILD, "DENY-MECHANISM"),
    # A keyword-shaped word in ARGUMENT position must stay an argument, or the
    # fix above buys a false deny for every ordinary read.
    ("a keyword-shaped argument is not a command word",
     "wc -l done", BUILD, "ALLOW"),
    ("a quoted paren is not a subshell for the write arm",
     "rg -n 'fn foo()' crates/", BUILD, "ALLOW"),
    # --- a relative target is placed against REPO_ROOT, which is the shell's
    # base only until a `cd`. On the region arm the mismatch over-denies; on the
    # mechanism arm the polarity inverts and the SAME mismatch let a repo write
    # through. Measured ALLOWING against the real hook. RED-BEFORE/GREEN-AFTER.
    ("relative write after a cd — THE MEASURED BYPASS",
     "cd crates && tee ../HYLLA.md", BUILD, "DENY-MECHANISM"),
    ("relative redirection after a cd",
     "cd crates && echo x > ../HYLLA.md", BUILD, "DENY-MECHANISM"),
    ("cd through pushd is the same move",
     "pushd crates && tee ../HYLLA.md", BUILD, "DENY-MECHANISM"),
    ("a cd inside a shell payload binds that payload",
     "bash -c 'cd crates && tee ../HYLLA.md'", BUILD, "DENY-MECHANISM"),
    # The cd binds what FOLLOWS it. Asking first would refuse the segment that
    # names its own base, and an absolute target is placeable regardless.
    ("a bare cd writes nothing", "cd crates", BUILD, "ALLOW"),
    ("an absolute target survives a cd",
     f"cd crates && tee {SCRATCH}/out.txt", BUILD, "ALLOW"),
    ("a cd with no write is not a write",
     "cd crates && cargo check -p hylla-model", BUILD, "ALLOW"),
    # --- the PAREN is the one command-position opener `split_segments` cannot
    # see: it cuts on `; | & && || newline` and nothing else, so a subshell, a
    # case arm and a function suffix all survive into one segment. The git arm
    # always re-split; the write arm could not, because shlex drops the quotes
    # that tell `rg 'fn foo()'` from a real subshell. Asking the RAW segment
    # separates them. Both starred forms measured ALLOWING against the real
    # hook. RED-BEFORE / GREEN-AFTER.
    ("write in a case arm — THE MEASURED BYPASS",
     "case x in x) tee HYLLA.md;; esac", BUILD, "DENY-MECHANISM"),
    ("subshell hiding a cd before a relative write — THE MEASURED BYPASS",
     "(cd crates && tee ../HYLLA.md)", BUILD, "DENY-MECHANISM"),
    ("a bare subshell write", "(tee HYLLA.md)", BUILD, "DENY-MECHANISM"),
    ("a case arm opened with a paren too",
     "case x in (x) tee HYLLA.md;; esac", BUILD, "DENY-MECHANISM"),
    ("a write in the SECOND case arm",
     "case x in a) : ;; b) tee HYLLA.md;; esac", BUILD, "DENY-MECHANISM"),
    ("an alternation pattern is still a case arm",
     "case x in a|x) tee HYLLA.md;; esac", BUILD, "DENY-MECHANISM"),
    ("an in-place edit in a case arm",
     "case x in x) sed -i s/a/b/ HYLLA.md;; esac", BUILD, "DENY-MECHANISM"),
    ("a function body is reached through its paren suffix",
     "f() { tee HYLLA.md; }", BUILD, "DENY-MECHANISM"),
    ("a subshell nested in a loop body",
     "for x in 1; do (cd crates && tee ../HYLLA.md); done",
     BUILD, "DENY-MECHANISM"),
    ("a doubled subshell nests no better",
     "((cd crates && tee ../HYLLA.md))", BUILD, "DENY-MECHANISM"),
    ("a cd inside a subshell binds the segments after it",
     "(cd crates); tee HYLLA.md", BUILD, "DENY-MECHANISM"),
    # --- the KEYWORD spelling of a function, which carries no paren at all, so
    # the case above proves the word-SPLITTER and proves nothing about the
    # keyword logic. The name is the head's operand, not a command word;
    # yielding it CLOSED command position and `{` is not punctuation, so the
    # body was never examined. Measured ALLOWING against the real hook.
    # RED-BEFORE / GREEN-AFTER.
    ("a function body behind the KEYWORD spelling — THE MEASURED BYPASS",
     "function f { tee HYLLA.md; }", BUILD, "DENY-MECHANISM"),
    ("an in-place edit behind the keyword spelling",
     "function f { sed -i s/a/b/ HYLLA.md; }", BUILD, "DENY-MECHANISM"),
    ("both spellings at once", "function f() { tee HYLLA.md; }", BUILD,
     "DENY-MECHANISM"),
    ("a subshell body behind the keyword spelling",
     "function f ( tee HYLLA.md )", BUILD, "DENY-MECHANISM"),
    ("a keyword function nested in a loop body",
     "for x in 1; do function f { tee HYLLA.md; }; done", BUILD,
     "DENY-MECHANISM"),
    # `coproc`'s name is OPTIONAL, so both spellings must reach the body: read
    # off the head alone, the named form hides it and the bare form has its
    # command word swallowed as a name.
    ("a named coproc body", "coproc c { tee HYLLA.md; }", BUILD,
     "DENY-MECHANISM"),
    ("a bare coproc command", "coproc tee HYLLA.md", BUILD, "DENY-MECHANISM"),
    ("a coproc body with no name", "coproc { tee HYLLA.md; }", BUILD,
     "DENY-MECHANISM"),
    # The guards: re-splitting must not refuse the work builders exist to do,
    # and a paren-bearing segment is ordinary in a build lane.
    ("a subshell running cargo", "(cargo check -p hylla-model)", BUILD, "ALLOW"),
    ("a subshell that cds and builds",
     "(cd crates && cargo check -p hylla-model)", BUILD, "ALLOW"),
    ("a case arm running cargo",
     "case x in x) cargo check -p hylla-model;; esac", BUILD, "ALLOW"),
    ("a subshell running rg", "(rg -n 'fn main' crates/)", BUILD, "ALLOW"),
    # `)` ENDS the simple command, so it is not one of its arguments — offered
    # as a write target it refused an out-of-repo write for a path that is not
    # one.
    ("an absolute target survives a subshell cd",
     f"(cd crates && tee {SCRATCH}/out.txt)", BUILD, "ALLOW"),
    ("an arithmetic command is not a subshell write",
     "(( i = 1 )); echo done", BUILD, "ALLOW"),
    # --- a carrier payload that OPENS with a paren. The payload arrives as one
    # quoted word, so the segment holds no unquoted paren and the outer arms see
    # only `bash`; the recursion is the whole guard, and the paren re-split ran
    # BEFORE the payload was extracted, so `-c` handed the recursion the bare
    # `(` and the eval word list ended at it. Both spellings measured ALLOWING
    # against the real hook. RED-BEFORE / GREEN-AFTER.
    ("a paren-led bash payload — THE MEASURED BYPASS",
     'bash -c "(cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    ("a paren-led sh payload", 'sh -c "(cp a HYLLA.md)"', BUILD,
     "DENY-MECHANISM"),
    ("a paren-led eval payload", 'eval "(cp a HYLLA.md)"', BUILD,
     "DENY-MECHANISM"),
    # The paren-free control. Already denied, so it separates the fix from a
    # regression in the carrier recursion itself.
    ("the paren-free payload — GREEN/GREEN control",
     'bash -c "cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    # The guard, which may only say NO: an inert payload keeps running, so the
    # fix reads the wrapped body and is not a paren blocklist.
    ("a paren-led payload that only reads — GREEN/GREEN control",
     'bash -c "(rg -c x HYLLA.md)"', BUILD, "ALLOW"),
    # The git arm rides the same recursion, so the same shape hid a commit.
    ("a paren-led payload hiding git commit",
     'bash -c "(git commit -m x)"', BUILD, "DENY-GIT"),
    # --- the SAME extraction, one word further along. A paren that is not the
    # FIRST word still opens the subshell bash runs, and the eval word list
    # ended at it: both spellings measured ALLOWING against the real hook.
    ("a paren-led eval payload behind a leading word — MEASURED",
     'eval "true;" "(cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    ("its git twin behind a leading word — MEASURED",
     'eval "true;" "(git commit -m x)"', BUILD, "DENY-GIT"),
    # --- the option terminator, which the shell consumes and the extractor
    # judged: the payload read was `--` itself. Also measured ALLOWING.
    ("a payload behind the option terminator — MEASURED",
     'bash -c -- "cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    ("the terminator composed with the paren shape",
     'bash -c -- "(cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    ("its git twin behind the terminator", 'sh -c -- "(git commit -m x)"',
     BUILD, "DENY-GIT"),
    # The guards, which may only say NO: an inert payload behind either shape
    # keeps running, so the fix reads the body and is not a shape blocklist.
    ("a reading payload behind a leading word — GREEN/GREEN control",
     'eval "true;" "(rg -c x HYLLA.md)"', BUILD, "ALLOW"),
    ("a reading payload behind the terminator — GREEN/GREEN control",
     'bash -c -- "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    # An env assignment before the carrier is skipped by the effective-command
    # index, so the carrier is still found. Verified by bytes, never by a row.
    ("a paren-led payload behind an env prefix",
     'X=1 bash -c "(cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    # Nested spellings of the same shape. Each reaches the recursion through a
    # different opener, and the recursion re-asks the whole string.
    ("a doubled paren-led payload", 'bash -c "( (cp a HYLLA.md) )"', BUILD,
     "DENY-MECHANISM"),
    ("a brace-led payload", 'bash -c "{ cp a HYLLA.md; }"', BUILD,
     "DENY-MECHANISM"),
    ("a substituted payload is judged as its own body",
     'eval "$(cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    ("a paren-led payload behind an assignment",
     'bash -c "x=1; (cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    # The carrier itself inside a subshell: the outer re-split reaches the
    # carrier, and the payload it carries is still the wrapped body.
    ("a paren-led payload inside a subshell",
     '(bash -c "(cp a HYLLA.md)")', BUILD, "DENY-MECHANISM"),
    # --- a here-string into a shell. The payload stands in a REDIRECTION
    # operand, not behind a flag, and a redirection into a shell is a read — so
    # a flag-driven reading finds nothing and no write arm sees the body.
    ("a here-string bash payload",
     'bash <<< "cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    ("its git twin", 'bash <<< "git commit -m x"', BUILD, "DENY-GIT"),
    ("a here-string sh payload wrapping a subshell",
     'sh <<< "(cp a HYLLA.md)"', BUILD, "DENY-MECHANISM"),
    # The guard, which may only say NO: an inert payload keeps running, so the
    # fix reads the body rather than refusing the operator.
    ("a here-string payload that only reads — GREEN/GREEN control",
     'bash <<< "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    # A here-string on a NON-shell word feeds stdin DATA, not a command string,
    # so it stays what it is and the operator itself is not the trigger.
    ("a here-string into a reader is not a carrier — GREEN/GREEN control",
     "rg <<< x", BUILD, "ALLOW"),
    # Spellings of the same one redirection: bash reads its stdin script with or
    # without `-s`, a bare `-` is the same request, and the body may be glued to
    # the operator.
    ("a here-string behind the stdin flag", 'bash -s <<< "cp a HYLLA.md"',
     BUILD, "DENY-MECHANISM"),
    ("a here-string behind a bare dash", 'bash - <<< "cp a HYLLA.md"', BUILD,
     "DENY-MECHANISM"),
    ("a here-string glued to the operator", 'bash <<<"cp a HYLLA.md"', BUILD,
     "DENY-MECHANISM"),
    # --- EVERY OPERAND OF A SHELL WORD IS A PAYLOAD. An extractor picking ONE
    # of them is what a spelling walks past: bash applies fd-0 redirections left
    # to right so the LAST here-string is the script, a redirection may stand
    # BEFORE the command word, eval joins its whole word list, and bash consumes
    # exactly one `--` so a doubled one puts the real string one word further on.
    ("the SECOND here-string is the script bash runs",
     'bash <<< "rg -c x HYLLA.md" <<< "cp a HYLLA.md"', BUILD,
     "DENY-MECHANISM"),
    ("its git twin", 'bash <<< "rg -c x HYLLA.md" <<< "git push"', BUILD,
     "DENY-GIT"),
    ("a here-string standing BEFORE the command word",
     '<<< "cp a HYLLA.md" bash', BUILD, "DENY-MECHANISM"),
    ("its git twin", '<<< "git push" bash', BUILD, "DENY-GIT"),
    ("eval words AFTER a paren body still run",
     'eval "(true)" "; cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    ("its git twin", 'eval "(true)" "git push"', BUILD, "DENY-GIT"),
    # bash runs the SECOND `--` as its script and the next word is `$0`, which a
    # script reaches with `eval "$1"` — so a positional is a payload, not data.
    ("a doubled option terminator",
     'bash -c -- -- "cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    ("its git twin", 'bash -c -- -- "git push"', BUILD, "DENY-GIT"),
    # The guards, which may only say NO: an all-inert spelling of each shape
    # keeps running, so the rule is the operand union and not an operator
    # blocklist.
    ("two reading here-strings — GREEN/GREEN control",
     'bash <<< "rg -c x HYLLA.md" <<< "wc -l HYLLA.md"', BUILD, "ALLOW"),
    ("a reading here-string before the command word — GREEN/GREEN control",
     '<<< "rg -c x HYLLA.md" bash', BUILD, "ALLOW"),
    ("a reading eval tail after a paren body — GREEN/GREEN control",
     'eval "(true)" "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    ("a reading -c payload — GREEN/GREEN control",
     'bash -c "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    # --- THE SCRIPT IS NOT IN THE STRING. Four shapes, one cause: the bytes the
    # shell will execute stand outside the command, so nothing here can read
    # them and they can change between this verdict and the run. Pinned to their
    # OWN reason — the mechanism reason would send an agent hunting a write it
    # did not make.
    ("a script file operand", "bash f.sh", BUILD,
     "DENY-CLOSED-SCRIPT"),
    ("an input redirection from a file", "bash < f.sh", BUILD,
     "DENY-CLOSED-SCRIPT"),
    ("a process-substitution operand",
     'bash <(echo "cp a HYLLA.md")', BUILD, "DENY-CLOSED-SCRIPT"),
    ("a script piped in from another segment", "cat f.sh | bash",
     BUILD, "DENY-CLOSED-SCRIPT"),
    ("the stdin flag with nothing in the string to read",
     "cat f.sh | bash -s", BUILD, "DENY-CLOSED-SCRIPT"),
    # NAMED RESIDUAL, and it is the cost of the rule rather than a defect: a
    # shell invoked with no readable script reads stdin, and which flags exit
    # before it does is an open set. So an inert `bash --version` is refused,
    # loudly, with the remedy in the reason.
    ("a flag-only shell invocation is refused too", "bash --version", BUILD,
     "DENY-CLOSED-SCRIPT"),
    # --- A POSITIONAL DOES NOT SATISFY STDIN. The stdin flag and a bare dash
    # both say the script arrives on fd 0; the word that follows becomes `$0`,
    # so the script is still outside the string. Counting collected operands
    # cannot tell that word from a here-string body, which DOES carry the
    # script — so the question is which operand SATISFIED stdin, not whether
    # any operand exists. Each row differs from the one above it by one word.
    ("a positional behind the stdin flag, script still piped",
     "cat f.sh | bash -s x", BUILD, "DENY-CLOSED-SCRIPT"),
    ("a positional behind a bare dash, script still piped",
     "cat f.sh | bash - x", BUILD, "DENY-CLOSED-SCRIPT"),
    ("a positional behind the stdin flag with no pipe at all",
     "bash -s x", BUILD, "DENY-CLOSED-SCRIPT"),
    ("the same shape under another shell name", "sh -s x", BUILD,
     "DENY-CLOSED-SCRIPT"),
    # The positional is still HANDED to the recursion — closing the shape must
    # not stop judging the word. A readable payload names the actionable cause,
    # so the git rule fires before the closed-script catch-all.
    ("its git twin keeps the git cause", 'cat f.sh | bash -s "git push"',
     BUILD, "DENY-GIT"),
    # The guards, which may only say NO: an operand that DOES satisfy stdin
    # keeps the shell open and judged, and a positional standing beside it is
    # inert data rather than evidence the script left the string.
    ("a here-string satisfies stdin past a positional — GREEN/GREEN control",
     'bash -s x <<< "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    ("its writing twin is still judged by the here-string body",
     'bash -s x <<< "cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    ("a positional after the command flag is `$0`, not a closed script",
     'bash -c "rg -c x HYLLA.md" arg0', BUILD, "ALLOW"),
    # --- A HERE-STRING SATISFIES THE DESCRIPTOR IT OPENS. `3<<<` opens fd 3 and
    # leaves fd 0 to the pipe, so the shell reads its script from bytes this
    # string does not hold while the body rides along as an operand. Reading the
    # operator past its fd prefix takes the body for the script and answers yes.
    ("a here-string on fd 3, script still piped",
     'cat f.sh | bash -s 3<<< "rg -c x HYLLA.md"', BUILD,
     "DENY-CLOSED-SCRIPT"),
    ("a here-string on fd 4 with no pipe at all",
     'bash -s 4<<< "rg -c x HYLLA.md"', BUILD, "DENY-CLOSED-SCRIPT"),
    # The body is still HANDED to the recursion, so a readable cause outranks
    # the catch-all and names the act rather than the shape.
    ("its git twin keeps the git cause",
     'cat f.sh | bash -s 3<<< "git push"', BUILD, "DENY-GIT"),
    ("its writing twin keeps the mechanism cause",
     'cat f.sh | bash -s 3<<< "cp a HYLLA.md"', BUILD, "DENY-MECHANISM"),
    # The guards, which may only say NO: fd 0 IS standard input, spelled either
    # way, so the shell has its script and stays open and judged. These
    # DISCRIMINATE — a rule that ignored the prefix allows the two
    # closed-script rows above while these three stay put, so the pair splits.
    ("an explicit fd 0 here-string past a pipe — GREEN/GREEN control",
     'cat f.sh | bash -s 0<<< "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    ("an explicit fd 0 here-string with no pipe — GREEN/GREEN control",
     'bash -s 0<<< "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    ("a bare here-string past a pipe — GREEN/GREEN control",
     'cat f.sh | bash -s <<< "rg -c x HYLLA.md"', BUILD, "ALLOW"),
    # The scope guards, which may only say NO: the closed-script rule belongs to
    # a SHELL command word. On any other word a file operand is data and a pipe
    # is a pipe, and refusing those would deny the ordinary reads this gate
    # exists to leave alone.
    ("a file operand of a reader is not a script — GREEN/GREEN control",
     "rg -c x f.sh", BUILD, "ALLOW"),
    ("an input redirection into a reader — GREEN/GREEN control",
     "rg -c x < f.sh", BUILD, "ALLOW"),
    ("a pipe into a reader — GREEN/GREEN control", "cat f.sh | rg -c x", BUILD,
     "ALLOW"),
    ("a loop body of subshells still builds",
     "for p in a b; do (cargo check -p $p); done", BUILD, "ALLOW"),
    ("a function defined to build", "f() { cargo check; }", BUILD, "ALLOW"),
    ("a keyword function defined to build",
     "function f { cargo check; }", BUILD, "ALLOW"),
    ("a keyword function writing outside the repo",
     f"function f {{ tee {SCRATCH}/out.txt; }}", BUILD, "ALLOW"),
    ("a coproc running cargo", "coproc cargo check -p hylla-model", BUILD,
     "ALLOW"),
    # A reserved word is reserved in COMMAND position only; anywhere else it is
    # an ordinary argument. Reopening position on the word itself would refuse
    # these, and a gate that refuses ordinary work is routed around.
    ("`function` as an argument is not a keyword",
     "rg -n function .claude/hooks", BUILD, "ALLOW"),
    ("a loop variable named for a mutator is not one",
     "for coproc in a b; do echo $coproc; done", BUILD, "ALLOW"),
    # `a b` is harmless whatever the walker does with it, so the case above
    # survived while the first loop WORD was still yielded as a command. A
    # NON-benign value is what makes the class consultation the reason it
    # passes.
    ("a loop VALUE named for a mutator is data too",
     "for coproc in tee rm; do echo $coproc; done", BUILD, "ALLOW"),

    # --- A DATA WORD AFTER A COMPOUND HEAD IS NOT A COMMAND WORD. Each was
    # reproduced DENYING against the real hook: a loop variable, a loop value,
    # a case subject and a conditional operand are data to POSIX and to bash,
    # and a gate that refuses ordinary work is routed around rather than fixed.
    ("a loop variable named for the forge",
     'for git in a b; do echo "$git"; done', BUILD, "ALLOW"),
    ("a case subject named for the forge",
     "case git in x) echo ok;; esac", BUILD, "ALLOW"),
    ("a conditional operand named for the forge",
     "[[ git == value ]]", BUILD, "ALLOW"),
    ("loop VALUES that name a forge subcommand",
     'for coproc in git push; do echo "$coproc"; done', BUILD, "ALLOW"),
    ("select word list naming a forge subcommand",
     'select coproc in git push; do echo "$coproc"; done', BUILD, "ALLOW"),
    # The boundary MOVES rather than only widening: a command genuinely in
    # command position after a compound head is still judged, and the classes
    # where a command legitimately follows keep position OPEN.
    ("a do body after a data-taking head is still scanned",
     'for git in a b; do git push; done', BUILD, "DENY"),
    ("a case arm under a forge-named subject is still scanned",
     "case git in x) git push;; esac", BUILD, "DENY"),
    ("a then body after a conditional is still scanned",
     "if [[ git == value ]]; then git push; fi", BUILD, "DENY"),
    ("a write in a do body after a data-taking head",
     'for git in a b; do tee HYLLA.md; done', BUILD, "DENY-MECHANISM"),
    ("a write in a case arm under a forge-named subject",
     "case git in x) tee HYLLA.md;; esac", BUILD, "DENY-MECHANISM"),
    ("a write in a then body after a conditional",
     "if [[ git == value ]]; then tee HYLLA.md; fi", BUILD, "DENY-MECHANISM"),
    # Each non-builder unconfined persona is named LITERALLY: confining one by
    # omission disables the work it is assigned. cas_probe executes GF-P1.
    ("cas_probe runs python3", "python3 -B probe.py", "cas_probe", "ALLOW"),
    ("cas_closeout writes a doc through the shell",
     "cat > docs/HANDOFF.md", "cas_closeout", "DENY-MECHANISM"),
    ("Explore agent writes tmp", "cat > /tmp/x", EXPLORE, "ALLOW"),
    # --- the pre-existing git rule must survive the change ---
    ("planner git commit still denied", "git commit -m x", PLAN, "DENY"),
    ("builder git commit still denied", "git commit -m x", BUILD, "DENY"),
    ("builder git push still denied", "git push", BUILD, "DENY"),
    ("orchestrator (no agent_type) unrestricted", "git commit -m x", None, "ALLOW"),
    ("orchestrator writes anywhere", "cat > /tmp/x", None, "ALLOW"),
    # --- wrapper builtins must not launder a denied git subcommand ---
    ("command git commit", "command git commit -m x", BUILD, "DENY"),
    ("builtin git commit", "builtin git commit -m x", BUILD, "DENY"),
    ("exec git push", "exec git push", BUILD, "DENY"),
    ("nohup git commit", "nohup git commit -m x", BUILD, "DENY"),
    ("env git commit", "env git commit -m x", BUILD, "DENY"),
    ("sudo git push", "sudo git push", BUILD, "DENY"),
    ("time git commit", "time git commit -m x", BUILD, "DENY"),
    ("timeout git push", "timeout 5 git push", BUILD, "DENY"),
    ("stdbuf git commit", "stdbuf -oL git commit -m x", BUILD, "DENY"),
    ("nested command builtin git", "command builtin git commit -m x", BUILD, "DENY"),
    ("wrapper with env assign", "FOO=1 command git commit -m x", BUILD, "DENY"),
    ("xargs git commit", "xargs git commit", BUILD, "DENY"),
    # --- the gate must know WHERE the command word is. Both holes below were
    # measured ALLOWING against the real hook, suspect-versus-control.
    # RED-BEFORE / GREEN-AFTER.
    #
    # `xargs` takes its trailing arguments from stdin, so argv holds a bare
    # `git` the git rule reads as harmless while the subcommand arrives down the
    # pipe. The write arm has the same shape: `tee` with zero argv targets.
    ("xargs takes the subcommand from stdin — THE MEASURED BYPASS",
     "echo notes list | xargs git", BUILD, "DENY-UNNAMEABLE"),
    ("xargs stdin bypass, refuting observation from the node",
     "echo push | xargs git", BUILD, "DENY-UNNAMEABLE"),
    ("xargs stdin bypass under a write-confined persona",
     "echo push | xargs git", PLAN, "DENY-UNNAMEABLE"),
    ("xargs hides a write target from the confinement arm",
     "echo /etc/zzz | xargs tee", PLAN, "DENY-UNNAMEABLE"),
    ("xargs is refused even wrapping a read", "xargs git log", BUILD,
     "DENY-UNNAMEABLE"),
    # A value-taking option's VALUE became the command word, so the real command
    # was never in command position again.
    ("a wrapper flag's value became the command word — THE MEASURED BYPASS",
     "timeout -s cat 5 git notes list", BUILD, "DENY"),
    ("the same hole under the unconfined persona the write arm never covers",
     "env -u FOO git notes list", BUILD, "DENY"),
    ("long option with a separate value", "env --unset FOO git push", BUILD,
     "DENY"),
    ("long option with an attached value", "env --unset=FOO git push", BUILD,
     "DENY"),
    ("timeout kill-after value", "timeout -k 5 30 git push", BUILD, "DENY"),
    ("timeout signal value", "timeout -s TERM 5 git push", BUILD, "DENY"),
    ("nice adjustment value", "nice -n 5 git push", BUILD, "DENY"),
    ("ionice class value", "ionice -c 2 git push", BUILD, "DENY"),
    ("exec argv0 value", "exec -a x git push", BUILD, "DENY"),
    ("end-of-options marker still reaches the command",
     "env -u FOO -- git push", BUILD, "DENY"),
    # An option the grammar does not model, and an operand that is not the
    # wrapper's own, are UNPROVABLE — the allowlist shrinks authority on the
    # spelling nobody anticipated instead of skipping it.
    ("an unmodelled wrapper option is refused",
     "timeout --zzz 5 git status", BUILD, "DENY-UNNAMEABLE"),
    ("an unmodelled short option is refused", "env -Q git status", BUILD,
     "DENY-UNNAMEABLE"),
    ("a missing duration operand is refused", "timeout git status", BUILD,
     "DENY-UNNAMEABLE"),
    ("env -S carries its own command string", "env -S 'git push' git status",
     BUILD, "DENY-UNNAMEABLE"),
    ("sudo runs under another identity", "sudo git status", BUILD,
     "DENY-UNNAMEABLE"),
    ("doas likewise", "doas git status", BUILD, "DENY-UNNAMEABLE"),
    # GUARD: the modelled forms must still resolve to the command they wrap, so
    # a read stays a read. A wrapper that denies everything is not a fix.
    ("timeout signal value on a read", "timeout -s TERM 30 git log", BUILD,
     "ALLOW"),
    ("timeout fractional duration", "timeout 1.5m git log", BUILD, "ALLOW"),
    ("timeout flag with no value", "timeout --foreground 5 git log", BUILD,
     "ALLOW"),
    ("env unset on a read", "env -u FOO git status", BUILD, "ALLOW"),
    ("env ignore-environment on a read", "env -i git status", BUILD, "ALLOW"),
    ("nice adjustment on a read", "nice -n 5 git log", BUILD, "ALLOW"),
    ("stdbuf attached value on a read", "stdbuf -oL git log", BUILD, "ALLOW"),
    ("setsid on a read", "setsid git status", BUILD, "ALLOW"),
    # --- the git arm reached only commands whose RAW TEXT spelled `git` on a
    # word boundary. Every case below was measured ALLOWING under BUILD and
    # DENYING under PLAN, suspect-versus-control: the write arm caught the
    # leftovers for a confined persona, so the hole was invisible there and
    # total for the personas whose write freedom leaves the git rule alone.
    # Each spelling is asserted on BOTH arms — a BUILD-only pin would not show
    # the asymmetry, and a PLAN-only pin was already green.
    #
    # QUOTING. A quote or an escape is erased before execution, so the word the
    # shell runs is `git` however many of them are threaded through it.
    ("a backslash inside the command word — THE MEASURED BYPASS",
     "g\\it notes list", BUILD, "DENY"),
    ("the same spelling under a confined persona", "g\\it notes list", PLAN,
     "DENY"),
    ("an empty double-quote pair inside the command word",
     'gi""t push', BUILD, "DENY"),
    ("an empty double-quote pair, confined arm", 'gi""t push', PLAN, "DENY"),
    ("a single-quoted first letter", "'g'it push", BUILD, "DENY"),
    ("a single-quoted first letter, confined arm", "'g'it push", PLAN, "DENY"),
    ("every letter escaped", "\\g\\i\\t push", BUILD, "DENY"),
    ("gh spelled with an escape", "g\\h pr merge 1", BUILD, "DENY"),
    ("gh spelled with an escape, confined arm", "g\\h pr merge 1", PLAN,
     "DENY"),
    # INDIRECTION. No quoting trick here at all: the word `git` is absent from
    # the launcher's own position, so a lexical test of the raw string has
    # nothing to match even when the launcher is spelled out in full.
    ("a launcher hides the command word from a raw-text test",
     "env -u FOO g\\it push", BUILD, "DENY"),
    ("xargs takes the escaped spelling from stdin", "echo push | xargs g\\it",
     BUILD, "DENY-UNNAMEABLE"),
    ("an env assignment before the escaped spelling", "PATH=/x g\\it push",
     BUILD, "DENY"),
    # A FOURTH SHAPE: the command word is reached through shell GRAMMAR the raw
    # text never puts next to `git` — a nested payload, a subshell, a compound
    # construct, a separator. command_word_indices already resolves all of
    # these; the prefilter is what kept them from ever being asked.
    ("a shell payload carrying the escaped spelling", "bash -c 'g\\it push'",
     BUILD, "DENY"),
    ("a subshell carrying the escaped spelling", "(g\\it push)", BUILD,
     "DENY"),
    ("a compound construct carrying the escaped spelling",
     "if true; then g\\it push; fi", BUILD, "DENY"),
    ("a separator after an allowed command", "cd /tmp && g\\it push", BUILD,
     "DENY"),
    # GUARD, both arms. The letters `git`/`gh` appear as ordinary data in
    # arguments, paths and patterns constantly; judging every command must not
    # start refusing them. One control per accept.
    ("plain text containing the letters", "echo digits", BUILD, "ALLOW"),
    ("a path segment containing the letters", "cat src/legit/x.rs", BUILD,
     "ALLOW"),
    ("a search pattern naming git", "rg 'gitignore'", BUILD, "ALLOW"),
    ("a search pattern naming git, confined arm", "rg 'gitignore'", PLAN,
     "ALLOW"),
    ("git as an ARGUMENT is not in command position", "grep -r git .", BUILD,
     "ALLOW"),
    ("an ordinary build command", "cargo build", BUILD, "ALLOW"),
    ("a dotfile directory named for the forge", "ls .github", BUILD, "ALLOW"),
    ("a wrapper in front of an ordinary command", "env -C app pnpm test",
     BUILD, "ALLOW"),
    ("the letters inside a longer word", "echo agitate", BUILD, "ALLOW"),
    # A word that merely BEGINS `git` is a different program, and the escape
    # that produced it does not reassemble into the command word.
    ("an escaped space makes one word that is not git", "git\\ push", BUILD,
     "ALLOW"),
    # The cost, pinned so it stays visible: a command word that cannot be
    # NAMED cannot be shown not to be git, so the unconfined arm now refuses
    # the same unprovable shapes the confined arm always refused. These carry
    # no git text at all — they are here because the verdict they get is the
    # only honest one, and because a future fast path would silently restore
    # the hole by making them allow again.
    ("stdin-supplied argv is unprovable even with no git text",
     "find . -name '*.tmp' | xargs rm", BUILD, "DENY-UNNAMEABLE"),
    ("another identity is unprovable even with no git text",
     "sudo pkill -f node", BUILD, "DENY-UNNAMEABLE"),
    ("a substitution in command position is unprovable",
     "$(rustc --print sysroot)/bin/cargo build", BUILD, "DENY-UNNAMEABLE"),
    ("an unmodelled launcher option is unprovable",
     "timeout --zzz 5 cargo build", BUILD, "DENY-UNNAMEABLE"),
    # ...and the counterpart: a NAMED command word resolves, so the ordinary
    # unconfined workload keeps running. A gate that denied these would be
    # routed around rather than fixed.
    ("a modelled launcher still resolves to an ordinary command",
     "timeout 30 cargo nextest run -p hylla-model", BUILD, "ALLOW"),
    ("an env assignment before an ordinary command",
     f"CARGO_TARGET_DIR={GATE_DIR} cargo check -p hylla-cli",
     BUILD, "ALLOW"),
    ("a pipe between two named commands", "ls | head -5", BUILD, "ALLOW"),
    ("a loop over named commands", "for f in a b; do echo $f; done", BUILD,
     "ALLOW"),
    ("timeout on cargo for a write-confined persona",
     "timeout 30 cargo nextest run", PLAN, "ALLOW"),
    ("env assignment before cargo for a write-confined persona",
     "env FOO=1 cargo check", PLAN, "ALLOW"),
    ("wrapped write inside the cascade root still allowed",
     "timeout 5 cat > docs/cascades/00-2026-08-09-pdfcaps/notes.txt", PLAN,
     "ALLOW"),
    # wrappers must stay transparent for legitimate reads
    # the node writer is the ONLY write path; a copy of it is not
    ("node writer allowed",
     "python3 -B .claude/skills/cascade/node.py set docs/cascades/x --id A "
     "--field status --value complete", PLAN, "ALLOW"),
    ("node writer via wrapper still allowed",
     "command python3 -B .claude/skills/cascade/node.py comment docs/cascades/x "
     "--id A --author p --body b --ts t", PLAN, "ALLOW"),
    ("a COPY of the node writer is refused",
     "python3 docs/cascades/x/node.py set docs/cascades/x --id A", PLAN, "DENY"),
    ("node writer plus a second script refused",
     "python3 .claude/skills/cascade/node.py evil.py", PLAN, "DENY"),
    # --- the three suites. A QA lens whose validation_plan IS a suite cannot
    # execute its own node without these. RED-BEFORE / GREEN-AFTER.
    ("QA runs the checker suite (its own validation_plan)",
     "python3 -B .claude/skills/cascade/check_nodes_test.py", QAF, "ALLOW"),
    ("QA runs the node-writer suite",
     "python3 -B .claude/skills/cascade/node_test.py", QAF, "ALLOW"),
    ("QA runs this gate's suite",
     "python3 -B .claude/hooks/subagent_gate_test.py", QAF, "ALLOW"),
    # Planted copies under the write root. GREEN/GREEN controls: one per added
    # path, each denied before and after.
    ("planted copy of the checker suite — THE WIDENING",
     "python3 -B docs/cascades/z/.claude/skills/cascade/check_nodes_test.py", PLAN, "DENY"),
    ("planted copy of the node-writer suite — THE WIDENING",
     "python3 -B docs/cascades/z/.claude/skills/cascade/node_test.py", PLAN, "DENY"),
    ("planted copy of the gate suite — THE WIDENING",
     "python3 -B docs/cascades/z/.claude/hooks/subagent_gate_test.py", PLAN, "DENY"),
    # GREEN/GREEN controls on the surviving narrowing rules.
    ("exempt suite plus a second script refused",
     "python3 -B .claude/skills/cascade/node_test.py evil.py", PLAN, "DENY"),
    ("python3 -c stays refused alongside the suite exemptions",
     "python3 -c 'import os'", QAF, "DENY"),
    ("redirect into a node file still refused",
     "cat x > docs/cascades/x/A.json", PLAN, "DENY"),
    # wrappers must not launder a write past the confinement either
    ("wrapped interpreter", "command python3 -c 'x'", PLAN, "DENY"),
    ("wrapped tee outside scope", "command tee crates/x.rs", PLAN, "DENY"),
    ("wrapped rm outside scope", "env rm crates/x.rs", PLAN, "DENY"),
    ("wrapped cp outside scope", "nohup cp a crates/x.rs", PLAN, "DENY"),
    ("wrapped validator still allowed",
     "command python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/x",
     PLAN, "ALLOW"),
    ("command git status still allowed", "command git status", BUILD, "ALLOW"),
    ("env cargo build still allowed", "env cargo build", BUILD, "ALLOW"),
    ("timeout on a read is allowed", "timeout 5 git log", BUILD, "ALLOW"),
    # --- the interpreter word itself carrying the exemption. A write-confined
    # persona may legally write anywhere under docs/cascades/, so a BASENAME
    # match on the interpreter let it name its own file as python while the
    # pinned script rode along as an inert operand. Executed bypass, ALLOWED
    # identically with and without the file on disk. RED-BEFORE / GREEN-AFTER.
    ("planted interpreter running the validator — THE EXECUTED BYPASS",
     "docs/cascades/python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    ("planted interpreter spelled with ./",
     "./docs/cascades/python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    ("planted interpreter claiming the node-writer exemption — WRITE authority",
     "docs/cascades/python3 -B .claude/skills/cascade/node.py set "
     "docs/cascades/x --id A --field status --value complete", PLAN, "DENY"),
    ("planted interpreter claiming a suite exemption",
     "docs/cascades/python3 -B .claude/hooks/subagent_gate_test.py", QAF,
     "DENY"),
    ("planted interpreter behind a wrapper",
     "command docs/cascades/python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    ("planted interpreter reached through ..",
     "docs/cascades/../docs/cascades/python3 -B "
     ".claude/skills/cascade/check_nodes.py docs/cascades/x", PLAN, "DENY"),
    ("planted interpreter named absolutely inside the writable root",
     f"{ROOT}/docs/cascades/python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    # An interpreter OUTSIDE the writable root is still undecidable here — the
    # gate cannot show what a path resolves to at spawn time, and the exemption
    # shrinks rather than guesses.
    ("a path-spelled system interpreter is undecidable, so refused",
     "/usr/bin/python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    # GREEN/GREEN control: the exemption is what grants these, so the same
    # planted word without a pinned script must stay denied for its own reason.
    ("planted interpreter with a non-pinned script stays denied",
     "docs/cascades/python3 -B evil.py", PLAN, "DENY"),
    # --- versioned and alternative interpreter spellings. A NAME set cannot
    # hold this line: `python3.13` is not the string `python3`, and this
    # machine carries python3.{10,11,12,13,14} on PATH. Executed bypass — a
    # write-confined QA persona ran python3.13 -c with a pathlib write and
    # wrote a real file. RED-BEFORE / GREEN-AFTER.
    ("versioned python -c — THE EXECUTED BYPASS",
     "python3.13 -c pass", PLAN, "DENY"),
    ("versioned python running a script",
     "python3.12 -B write_anywhere.py", PLAN, "DENY"),
    ("versioned python by absolute path",
     "/opt/homebrew/bin/python3.13 -c 'open(\"/tmp/x\",\"w\")'", PLAN, "DENY"),
    ("versioned python behind a wrapper",
     "env python3.13 -c pass", PLAN, "DENY"),
    ("versioned python cannot claim the node-writer exemption",
     f"python3.13 -B .claude/skills/cascade/node.py set docs/cascades/x "
     "--id A --field status --value complete", PLAN, "DENY"),
    # --- the pin is satisfied by a path python never RUNS. `-c` and `-m`
    # replace the script with caller-supplied code while the pinned path rides
    # along as an inert operand, and clustering hides the spelling: `-Bc` is
    # `-c`, `-mevil` is `-m`. Executed bypass — the gate ALLOWED
    # `python3 -Bc <pathlib write> .claude/skills/cascade/node.py` for a
    # write-confined QA persona, and CPython runs the payload.
    # RED-BEFORE / GREEN-AFTER.
    ("clustered -Bc with the pinned path trailing — THE EXECUTED BYPASS",
     "python3 -Bc 'import pathlib;pathlib.Path(\"/tmp/x\").write_text(\"x\")' "
     ".claude/skills/cascade/node.py", QAF, "DENY"),
    ("clustered -Bc claiming the validator exemption",
     "python3 -Bc 'pass' .claude/skills/cascade/check_nodes.py", PLAN, "DENY"),
    ("clustered -Bc claiming a suite exemption",
     "python3 -Bc 'pass' .claude/hooks/subagent_gate_test.py", QAF, "DENY"),
    ("-m runs the module, not the pinned path",
     "python3 -m evilmod .claude/skills/cascade/node.py", PLAN, "DENY"),
    ("-m clustered with the pinned path trailing",
     "python3 -mevilmod .claude/skills/cascade/node.py", PLAN, "DENY"),
    ("-m after -B with the pinned path trailing",
     "python3 -B -m evilmod .claude/skills/cascade/node.py", PLAN, "DENY"),
    ("wrapped clustered -Bc cannot launder the pin either",
     "command python3 -Bc 'pass' .claude/skills/cascade/node.py",
     PLAN, "DENY"),
    ("stdin script with the pinned path trailing",
     "python3 - .claude/skills/cascade/node.py", PLAN, "DENY"),
    ("the pinned path as an OPTION VALUE is not the program",
     "python3 -X .claude/skills/cascade/node.py", PLAN, "DENY"),
    # --- the same pin defeated by an option the walk had never heard of. `-i`
    # inspects interactively AFTER the script and forces the prompt even when
    # stdin is a pipe, so the pinned writer runs to completion and then executes
    # whatever the pipe supplied; `--help` and `-V` exit before the script runs
    # at all, leaving the realpath pin proving the identity of something that
    # never executes. Third bypass of this exemption, which is why the option set
    # is now an allowlist. RED-BEFORE / GREEN-AFTER.
    ("-i runs stdin after the pinned writer — THE POST-RUN EXEC",
     "python3 -i .claude/skills/cascade/node.py --help", PLAN, "DENY"),
    ("-i clustered after -B",
     "python3 -Bi .claude/skills/cascade/node.py --help", PLAN, "DENY"),
    ("-i clustered before -B",
     "python3 -iB .claude/skills/cascade/node.py --help", PLAN, "DENY"),
    ("-i on the validator too",
     "python3 -i .claude/skills/cascade/check_nodes.py docs/cascades/x",
     PLAN, "DENY"),
    ("-i on an exempt suite",
     "python3 -i .claude/hooks/subagent_gate_test.py", QAF, "DENY"),
    ("--help means the pinned path never runs",
     "python3 --help .claude/skills/cascade/node.py", PLAN, "DENY"),
    ("-V means the pinned path never runs",
     "python3 -V .claude/skills/cascade/check_nodes.py", PLAN, "DENY"),
    ("--version means the pinned path never runs",
     "python3 --version .claude/skills/cascade/node.py", PLAN, "DENY"),
    ("-h means the pinned path never runs",
     "python3 -h .claude/skills/cascade/node.py", PLAN, "DENY"),
    # The allowlist's own property: an option nobody has classified costs the
    # exemption instead of defeating it.
    ("an option outside the safe set costs the exemption",
     "python3 -x .claude/skills/cascade/node.py --help", PLAN, "DENY"),
    ("an invented option costs the exemption",
     "python3 -Z .claude/skills/cascade/node.py --help", PLAN, "DENY"),
    ("an invented LONG option costs the exemption",
     "python3 --not-a-real-option .claude/skills/cascade/node.py", PLAN, "DENY"),
    # The controls that keep the exempt nodes executable: the inert options a
    # validation_plan actually spells must still reach the exemption.
    ("-B node writer beside the -i case — GREEN/GREEN control",
     "python3 -B .claude/skills/cascade/node.py --help", PLAN, "ALLOW"),
    ("bare validator beside the -i case — GREEN/GREEN control",
     "python3 .claude/skills/cascade/check_nodes.py docs/cascades/x",
     PLAN, "ALLOW"),
    ("-B gate suite beside the -i case — GREEN/GREEN control",
     "python3 -B .claude/hooks/subagent_gate_test.py", QAF, "ALLOW"),
    # The audit hook's suite is exempt on the same terms, and a QA lens whose
    # validation_plan names it cannot execute its own node without this.
    ("-B audit suite from a QA persona — GREEN/GREEN control",
     "python3 -B .claude/hooks/agent_audit_test.py", QAF, "ALLOW"),
    ("clustered inert options still reach the exemption — GREEN/GREEN control",
     "python3 -BEsS .claude/skills/cascade/node.py --help", PLAN, "ALLOW"),
    # --- the pin is satisfied while the IMPORT is redirected. The persona may
    # legally write a .py under docs/cascades/, and PYTHONPATH puts that dir
    # ahead of the stdlib the exempt scripts import — measured sys.path[1] vs
    # stdlib sys.path[3], with argparse/json/pathlib unloaded at startup. So a
    # planted module runs inside the exempted run without the path ever
    # changing. RED-BEFORE / GREEN-AFTER.
    ("PYTHONPATH ahead of the node writer — THE IMPORT HIJACK",
     "PYTHONPATH=docs/cascades python3 -B .claude/skills/cascade/node.py set "
     "docs/cascades/x --id A --field status --value complete", QAF, "DENY"),
    ("PYTHONPATH ahead of the validator",
     "PYTHONPATH=docs/cascades python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    ("PYTHONPATH ahead of an exempt suite",
     "PYTHONPATH=docs/cascades python3 -B .claude/hooks/subagent_gate_test.py",
     QAF, "DENY"),
    ("the assignment behind a wrapper is the same assignment",
     "env PYTHONPATH=docs/cascades python3 -B .claude/skills/cascade/node.py "
     "block docs/cascades/x --id A --on B", PLAN, "DENY"),
    ("a quoted value is still an assignment",
     "PYTHONPATH='docs/cascades' python3 -B .claude/skills/cascade/node.py "
     "--help", PLAN, "DENY"),
    # Not a variable-NAME set: the refusal is of the assignment, so a variable
    # nobody enumerated is refused for the same reason as PYTHONPATH.
    ("PYTHONSTARTUP is refused without being named",
     "PYTHONSTARTUP=docs/cascades/x.py python3 -B "
     ".claude/skills/cascade/node.py --help", PLAN, "DENY"),
    ("an invented variable is refused too",
     "HYLLA_NOT_A_REAL_VAR=1 python3 -B .claude/skills/cascade/check_nodes.py "
     "docs/cascades/x", PLAN, "DENY"),
    # The pin, not the value: a value outside the repo is no safer, because
    # nothing here can know what the assignment does to the interpreter.
    ("an out-of-repo value does not rescue the assignment",
     "PYTHONPATH=/tmp/z python3 -B .claude/skills/cascade/node.py --help",
     PLAN, "DENY"),
    # The narrowing reaches the EXEMPTION only. A confined tool carries its
    # writes in argv, so an assignment changes nothing this gate relies on.
    ("an assignment before a confined tool is untouched",
     "PYTHONPATH=docs/cascades cat docs/cascades/x/A.json", PLAN, "ALLOW"),
    # The exemptions must still EXECUTE: breaking any of these makes the node
    # unexecutable by the persona it is assigned to.
    ("node writer, unprefixed — GREEN/GREEN control",
     "python3 -B .claude/skills/cascade/node.py --help", QAF, "ALLOW"),
    ("validator, unprefixed — GREEN/GREEN control",
     "python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/x",
     QAF, "ALLOW"),
    ("checker suite, unprefixed — GREEN/GREEN control",
     "python3 -B .claude/skills/cascade/check_nodes_test.py", PLAN, "ALLOW"),
    ("node-writer suite, unprefixed — GREEN/GREEN control",
     "python3 -B .claude/skills/cascade/node_test.py", PLAN, "ALLOW"),
    ("gate suite, unprefixed — GREEN/GREEN control",
     "python3 -B .claude/hooks/subagent_gate_test.py", PLAN, "ALLOW"),
    ("node writer under a longer option cluster — GREEN/GREEN control",
     "python3 -BE .claude/skills/cascade/node.py set docs/cascades/x --id A "
     "--field status --value complete", PLAN, "ALLOW"),
    ("validator with no options at all — GREEN/GREEN control",
     "python3 .claude/skills/cascade/check_nodes.py docs/cascades/x",
     PLAN, "ALLOW"),
    ("versioned perl", "perl5.34 -e 'open(F,\">\",\"/tmp/x\")'", PLAN, "DENY"),
    ("versioned ruby", "ruby2.7 -e 'File.write(\"/tmp/x\",1)'", PLAN, "DENY"),
    ("versioned shell -c", "bash5.2 -c 'cat > /tmp/x'", PLAN, "DENY"),
    # An allowlist refuses what it has never heard of, which is the property a
    # name set cannot have.
    ("an unheard-of binary is refused", "busybox sh -c 'cat > /tmp/x'",
     PLAN, "DENY"),
    ("a plain shell is refused", "bash -c 'cat > /tmp/x'", PLAN, "DENY"),
    ("awk is refused — `print > file` is outside argv",
     "awk '{print > \"/tmp/x\"}' a.txt", PLAN, "DENY"),
    ("find is refused — -exec is outside argv",
     "find . -name x -delete", PLAN, "DENY"),
    # The confinement is scoped to confined personas: a builder legitimately
    # runs any interpreter, in any spelling.
    ("builder runs a versioned python — GREEN/GREEN control",
     "python3.13 -c pass", BUILD, "ALLOW"),
    # Reads and toolchain runs the confined personas' own nodes name must
    # survive the inversion, or the fix is an outage.
    ("planner runs cargo — GREEN/GREEN control",
     "cargo nextest run -p hylla-model", PLAN, "ALLOW"),
    ("QA runs pnpm — GREEN/GREEN control", "pnpm test:e2e", QAF, "ALLOW"),
    ("planner runs sed without -i — GREEN/GREEN control",
     "sed -n 1,5p crates/hylla-model/src/lib.rs", PLAN, "ALLOW"),
    ("planner pipes reads — GREEN/GREEN control",
     "rg -n fn crates/ | head -20 | wc -l", PLAN, "ALLOW"),
    ("planner queries graphify — GREEN/GREEN control",
     "graphify query 'where is apply'", PLAN, "ALLOW"),
    # --- COMMAND SUBSTITUTION. A double quote is a quote region to the segment
    # splitter, which never enters `$( )`, so the command word read as `echo`
    # and a git mutation rode through. RED-BEFORE / GREEN-AFTER.
    ("double-quoted substitution hiding git push — THE BREACH",
     'echo "$(git push)"', BUILD, "DENY"),
    ("double-quoted substitution hiding git commit",
     'echo "$(git commit -m z)"', BUILD, "DENY"),
    ("double-quoted substitution hiding a mutating gh api",
     'echo "$(gh api -X POST /r)"', BUILD, "DENY"),
    ("unquoted substitution hiding git push",
     "echo $(git push)", BUILD, "DENY"),
    ("backtick substitution hiding git push",
     "echo `git push`", BUILD, "DENY"),
    ("backtick substitution inside double quotes",
     'echo "`git push`"', BUILD, "DENY"),
    # `x=$(...)` reads as one env assignment to the token scan, which skips it.
    ("env assignment swallowing a substitution",
     "x=$(git commit -m z)", BUILD, "DENY"),
    # bash falls back to command substitution when `$((` will not parse as
    # arithmetic, so the doubled paren must be ENTERED, not read as arithmetic
    # and skipped.
    ("$(( is entered, not skipped as arithmetic",
     "echo $((echo hi) && git push)", BUILD, "DENY"),
    ("substitution nested inside a substitution",
     'echo "$(echo $(git push))"', BUILD, "DENY"),
    ("substitution inside a shell -c payload",
     'bash -c "echo $(git push)"', BUILD, "DENY"),
    ("substitution in a later pipeline stage",
     'rg -n fn crates/ | head -5 && echo "$(git push)"', BUILD, "DENY"),
    # An unterminated substitution still names text bash would run.
    ("unterminated substitution fails closed",
     'echo "$(git push', BUILD, "DENY"),
    ("unterminated backtick fails closed",
     "echo `git push", BUILD, "DENY"),
    # The write half: the raw-redirect scanner skips quoted regions, so the
    # quoted form allowed while the unquoted one denied — the asymmetry.
    ("double-quoted substitution hiding a write into crates/",
     'echo "$(cat > crates/a.rs)"', PLAN, "DENY-CONFINED"),
    ("unquoted substitution hiding a write into crates/",
     "echo $(cat > crates/a.rs)", PLAN, "DENY-CONFINED"),
    ("substitution hiding a write to a node record",
     'echo "$(cat > docs/cascades/x/A.json)"', PLAN, "DENY"),
    # The substitution is masked out of the outer segment, so a computed
    # redirection target is refused for having no visible target.
    ("substitution as a redirection target denies as DANGLING",
     "echo x > $(echo p)", PLAN, "DENY-DANGLING"),
    # --- A MASKED SUBSTITUTION MUST NOT LEAVE A SHORTER *VALID* COMMAND.
    # Measured: the mask was a single space, so the outer segment degraded to
    # bare `git` — which the git rule calls harmless — and the gate ALLOWED
    # having proved nothing about it. The expanded spelling denied throughout,
    # so the direction of failure was the defect.
    ("substitution IN THE GIT SUBCOMMAND SLOT — THE DEGRADE-TO-BARE-GIT BYPASS",
     "git $(echo notes list)", BUILD, "DENY-SUBST"),
    ("the same bypass in backticks",
     "git `echo notes list`", BUILD, "DENY-SUBST"),
    ("and under a confined persona, where the write arm masked it",
     "git $(echo notes list)", PLAN, "DENY-SUBST"),
    ("expanded control — the form the bypass had to match",
     "git notes list", BUILD, "DENY"),
    # A substitution in COMMAND position is the command, so no word names it.
    ("substitution as the command word itself",
     "$(echo git) push", BUILD, "DENY-UNNAMEABLE"),
    ("substitution supplying a shell's whole -c payload",
     'bash -c $(echo "git push")', BUILD, "DENY-UNNAMEABLE"),
    # `gh`'s predicate reads the whole tail — `api` turns mutating on an `-X
    # POST` anywhere in it — so any substitution there hides the deciding word.
    ("substitution in gh's subcommand slot", "gh $(echo pr create)", BUILD,
     "DENY-SUBST"),
    # A CONDITIONAL subcommand is read-only only because of its ARGUMENTS, so a
    # substitution among them is the deciding word too.
    ("substitution supplying a conditional subcommand's arguments",
     "git branch $(echo -D x)", BUILD, "DENY-SUBST"),
    ("expanded control for the conditional arm",
     "git branch -D x", BUILD, "DENY"),
    # The write arm, same root cause: the mask deleted the word, so `tee`
    # reached the target loop with ZERO targets and nothing to refuse.
    ("substitution as a mutating command's target — THE WRITE-ARM BYPASS",
     "tee $(echo /tmp/evil.txt)", PLAN, "DENY"),
    ("expanded control for the write arm", "tee /tmp/evil.txt", PLAN, "DENY"),
    # --- THE GUARD, which may only say NO. A substitution that decides NOTHING
    # still allows, and the body keeps being judged on its own merits. Denying
    # inert use is what teaches route-around rather than BLOCKED.
    ("substitution as an ordinary argument — GREEN/GREEN control",
     "echo $(date)", PLAN, "ALLOW"),
    ("substitution supplying a read's pattern — GREEN/GREEN control",
     "grep $(cat pat) file", PLAN, "ALLOW"),
    # A read-only subcommand stays read-only whatever its arguments expand to.
    ("substitution among a READ-ONLY subcommand's arguments still allows",
     "git log --grep $(echo x)", BUILD, "ALLOW"),
    ("substitution as a read-only subcommand's operand still allows",
     "git diff $(echo HEAD)", BUILD, "ALLOW"),
    ("substitution in a git global flag's VALUE decides no authority",
     "git -c $(echo core.pager=cat) status", BUILD, "ALLOW"),
    # --- the guard, which may only say NO. Single quotes suppress both forms,
    # so that text never executes; denying it trains agents around the gate.
    ("single-quoted dollar-paren is inert text — GREEN/GREEN control",
     "echo '$(git push)'", BUILD, "ALLOW"),
    ("single-quoted backticks are inert text — GREEN/GREEN control",
     "echo '`git push`'", BUILD, "ALLOW"),
    ("escaped dollar-paren is inert text — GREEN/GREEN control",
     "echo \\$(git push)", BUILD, "ALLOW"),
    ("record prose carrying a dollar-paren still writes",
     "python3 -B .claude/skills/cascade/node.py replace docs/cascades/x --id a "
     "--field acceptance --value 'run $(cmd) and assert'", PLAN, "ALLOW"),
    ("a READ inside a substitution still allows — GREEN/GREEN control",
     'echo "$(git status)"', BUILD, "ALLOW"),
    ("an in-scope read inside a substitution allows — GREEN/GREEN control",
     'echo "$(cat docs/cascades/00-2026-08-09-pdfcaps/notes.txt)"',
     PLAN, "ALLOW"),
    ("arithmetic expansion allows for an unconfined persona",
     "echo $((1+2))", BUILD, "ALLOW"),
    ("a bare variable is not a substitution — GREEN/GREEN control",
     "echo $HOME", PLAN, "ALLOW"),
    # --- COMPOUND CONSTRUCTS. A construct is not a separator, so it survived
    # the segment split intact and the command word read as `(`, `{`, `then` or
    # `do` — never `git`. Not adversarial syntax: an ordinary loop over branches
    # trips it, so an honest agent was as unguarded as a deliberate one.
    # RED-BEFORE / GREEN-AFTER, every mutation case below.
    ("subshell hiding git push — THE BREACH", "(git push)", BUILD, "DENY"),
    ("brace group hiding git push", "{ git push; }", BUILD, "DENY"),
    ("if-then hiding git push", "if true; then git push; fi", BUILD, "DENY"),
    ("for-do hiding git push", "for f in x; do git push; done", BUILD, "DENY"),
    # The same read, in the constructs never handed to the fix: a position
    # tracker resolves them, a list of prefixes to skip would not.
    ("while-do hiding git push", "while true; do git push; done", BUILD, "DENY"),
    ("until-do hiding git commit",
     "until false; do git commit -m x; done", BUILD, "DENY"),
    ("else arm hiding git push",
     "if false; then true; else git push; fi", BUILD, "DENY"),
    ("elif arm hiding git push",
     "if false; then true; elif true; then git push; fi", BUILD, "DENY"),
    ("case arm hiding git push", "case x in x) git push;; esac", BUILD, "DENY"),
    ("function body hiding git push", "f() { git push; }", BUILD, "DENY"),
    # The paren spelling above is caught by the word-SPLITTER, so it says
    # nothing about the keyword one, which carries no paren.
    ("keyword function body hiding git push — THE MEASURED BYPASS",
     "function f { git push; }", BUILD, "DENY"),
    ("keyword function body hiding a mutating gh",
     "function f { gh pr merge 1; }", BUILD, "DENY"),
    ("coproc body hiding git push", "coproc c { git push; }", BUILD, "DENY"),
    ("bare coproc running git push", "coproc git push", BUILD, "DENY"),
    ("subshell nested in a loop body",
     "for f in x; do (git push); done", BUILD, "DENY"),
    ("brace group after &&", "true && { git push; }", BUILD, "DENY"),
    ("doubled paren", "((git push))", BUILD, "DENY"),
    ("negation before git", "! git push", BUILD, "DENY"),
    ("wrapper into a subshell", "time (git push)", BUILD, "DENY"),
    ("mutating gh inside a loop body",
     "for r in a; do gh pr merge $r; done", BUILD, "DENY"),
    ("backgrounded git — GREEN/GREEN control", "git push &", BUILD, "DENY"),
    # --- the guard, which may only say NO. Read-only git keeps working inside
    # every construct, or subagents lose the git they are unconditionally owed.
    ("read-only git in a subshell — GREEN/GREEN control",
     "(git status)", BUILD, "ALLOW"),
    ("read-only git in a brace group — GREEN/GREEN control",
     "{ git status; }", BUILD, "ALLOW"),
    ("read-only git in a for-do — GREEN/GREEN control",
     "for b in a; do git log --oneline; done", BUILD, "ALLOW"),
    ("read-only git in an if-then — GREEN/GREEN control",
     "if true; then git diff; fi", BUILD, "ALLOW"),
    ("read-only git in a keyword function — GREEN/GREEN control",
     "function f { git status; }", BUILD, "ALLOW"),
    # The separators must still SPLIT. Trading a construct hole for a separator
    # hole is not a fix, so each is asserted in both directions.
    ("pipe still splits, read side", "git status | head", BUILD, "ALLOW"),
    ("pipe still splits, mutation side",
     "echo x | git commit -F -", BUILD, "DENY"),
    ("&& still splits, read side", "cargo build && git log", BUILD, "ALLOW"),
    ("&& still splits, mutation side", "cargo build && git push", BUILD, "DENY"),
    ("; still splits, read side", "ls; git status", BUILD, "ALLOW"),
    ("; still splits, mutation side", "ls; git commit -m x", BUILD, "DENY"),
    # `&` ends a command exactly as `;` does, so the word after it is a command
    # word. Reading it as an argument of the backgrounded command let a mutation
    # ride behind any benign first word.
    ("& splits, mutation on the right — RED-BEFORE/GREEN-AFTER",
     "cat /tmp/a & git push", BUILD, "DENY"),
    ("& splits, gh mutation on the right — RED-BEFORE/GREEN-AFTER",
     "sleep 0 & gh pr merge 1", BUILD, "DENY"),
    ("& splits, mutation on the left", "git push & wc -l /tmp/a", BUILD, "DENY"),
    ("& splits, read side stays allowed", "sleep 0 & git status", BUILD, "ALLOW"),
    # The `&` of a redirection operator is not a separator. Cutting there strands
    # the redirection and judges a fragment no shell ever forms.
    ("fd duplication is not a separator", "git log 2>&1 | head", BUILD, "ALLOW"),
    ("&> redirection is not a separator",
     "cargo build &> /tmp/out", BUILD, "ALLOW"),
    (">& redirection is not a separator",
     "cargo build >& /tmp/out", BUILD, "ALLOW"),
    ("a quoted & is data, not a separator",
     'echo "a & git push"', BUILD, "ALLOW"),
    # A keyword is grammar only in COMMAND position, which is the shell's own
    # rule and the reason an argument that happens to spell one stays an
    # argument. Without it, `git` after any such word reads as a command.
    ("git as a grep argument stays an argument", "grep -r git .", BUILD, "ALLOW"),
    ("a keyword in argument position is a word", "echo done", BUILD, "ALLOW"),
    # A READ carries the keyword-shaped word: the oracle is that `done` stays an
    # argument, and a command that MUTATES it would answer the mechanism
    # question instead and prove nothing about tokenizing.
    ("a word after a keyword-shaped argument", "wc -l done", BUILD, "ALLOW"),
    ("a keyword-shaped argument does not open a command",
     "echo do git push", BUILD, "ALLOW"),
    # Parens break a word only where a shell accepts them. An interior `(` is a
    # bash syntax error, so breaking there denies text that never runs.
    ("parens inside a quoted argument", "rg -n 'fn foo()' crates/", PLAN, "ALLOW"),
    # `>(cmd)` and `<(cmd)` RUN cmd — bash-verified, the body touched a file.
    # The outer command word hid it, so the mutation arrived as `cat`/`diff`.
    ("write process substitution runs its body — RED-BEFORE/GREEN-AFTER",
     "cat >(git push)", BUILD, "DENY"),
    ("read process substitution runs its body — RED-BEFORE/GREEN-AFTER",
     "diff <(git push) /tmp/a", BUILD, "DENY"),
    ("gh mutation inside a process substitution",
     "cat >(gh pr merge 1)", BUILD, "DENY"),
    ("nested inside a shell payload",
     'bash -c "diff <(git commit -m x) /tmp/a"', BUILD, "DENY"),
    # A read-only body must resolve on its OWN merits. Refusing an ordinary
    # idiom is how a gate gets routed around instead of fixed.
    ("read-only body stays allowed", "diff <(git status) /tmp/a", BUILD, "ALLOW"),
    ("read-only body stays allowed for a write-confined persona",
     "diff <(git log --oneline) /tmp/a", PLAN, "ALLOW"),
    ("two read bodies in one command",
     "diff <(cat crates/a) <(cat crates/b)", PLAN, "ALLOW"),
    ("a non-git body is not a redirection target",
     "cat >(cat) /tmp/a", BUILD, "ALLOW"),
    # Confinement reaches the body, and names the body's own target.
    ("a write inside a process substitution is still a write",
     "tee >(cat > crates/x.rs)", PLAN, "DENY"),
    # Double quotes suppress process substitution — bash-verified, the body did
    # not run. Denying inert text teaches agents to route around the gate.
    ("a double-quoted >( is data", 'echo ">(git push)"', BUILD, "ALLOW"),
    ("a single-quoted <( is data", "echo '<(git push)'", BUILD, "ALLOW"),
    # `>&`/`&>`/`2>&1` are one character from `>(` and must not move.
    ("fd duplication is not a process substitution",
     "git log 2>&1 | head", BUILD, "ALLOW"),
    ("&> is not a process substitution",
     "cargo build &> /tmp/out", BUILD, "ALLOW"),
    (">& is not a process substitution",
     "cargo build >& /tmp/out", BUILD, "ALLOW"),

    # --- gh: the mutating surface is another project's and it grows, so only a
    # named read-only spelling passes. RED-BEFORE/GREEN-AFTER against a
    # mutating-name pattern.
    ("gh api POSTs by DEFAULT on -f, with no method token — THE BREACH",
     "gh api graphql -f query=mutation{x}", BUILD, "DENY"),
    ("-F is the same POST with no method token",
     "gh api /repos/x/y/issues -F title=z", BUILD, "DENY"),
    ("--input POSTs a body from a file",
     "gh api /repos/x/y/issues --input body.json", BUILD, "DENY"),
    ("--raw-field POSTs too",
     "gh api /repos/x/y/labels --raw-field name=z", BUILD, "DENY"),
    ("attached-value field flag is still a field flag",
     "gh api /repos/x/y -fname=z", BUILD, "DENY"),
    # GraphQL is POST-only at the endpoint and no parse here tells a query from
    # a mutation, so the endpoint is refused whole.
    ("gh api graphql denies even with no field flag",
     "gh api graphql", BUILD, "DENY"),
    # Verbs a name pattern never listed.
    ("gist create", "gh gist create /dev/null", BUILD, "DENY"),
    ("gist delete", "gh gist delete abc", BUILD, "DENY"),
    ("ssh-key add", "gh ssh-key add ~/.ssh/id.pub", BUILD, "DENY"),
    ("gpg-key add", "gh gpg-key add k.asc", BUILD, "DENY"),
    ("alias set mints a new top-level word",
     "gh alias set x 'pr merge'", BUILD, "DENY"),
    ("config set", "gh config set editor vim", BUILD, "DENY"),
    ("project item-create", "gh project item-create 1 --title z", BUILD, "DENY"),
    ("run rerun", "gh run rerun 123", BUILD, "DENY"),
    ("run cancel", "gh run cancel 123", BUILD, "DENY"),
    ("repo clone is not on the read set", "gh repo clone o/r", BUILD, "DENY"),
    ("an alias resolving to a mutation is an unrecognised word",
     "gh co 12", BUILD, "DENY"),
    ("a verb gh has not shipped yet denies",
     "gh pr teleport 12", BUILD, "DENY"),
    ("a topic gh has not shipped yet denies",
     "gh quantum list", BUILD, "DENY"),
    # The spellings the old pattern DID catch must stay caught.
    ("explicit -X POST", "gh api -X POST /repos/x/y/issues", BUILD, "DENY"),
    ("attached -XPOST", "gh api -XPOST /repos/x/y/issues", BUILD, "DENY"),
    ("--method=DELETE", "gh api --method=DELETE /repos/x/y", BUILD, "DENY"),
    ("a method flag with no value cannot be read",
     "gh api /repos/x/y -X", BUILD, "DENY"),
    ("pr create", "gh pr create -t x", BUILD, "DENY"),
    ("secret set", "gh secret set A -b z", BUILD, "DENY"),
    ("auth login", "gh auth login", BUILD, "DENY"),
    # --- THE GUARD, which may only say NO. Ordinary reads must still allow, on
    # BOTH persona arms — the write arm masks nothing here, and an over-denying
    # gate teaches route-around.
    ("plain GET api — GREEN/GREEN control",
     "gh api /repos/x/y", BUILD, "ALLOW"),
    ("explicit -X GET — GREEN/GREEN control",
     "gh api -X GET /repos/x/y", BUILD, "ALLOW"),
    ("-X GET carrying query fields is still a read",
     "gh api -X GET /search/issues -f q=repo:x", BUILD, "ALLOW"),
    ("paginated GET — GREEN/GREEN control",
     "gh api --paginate /repos/x/y/pulls", BUILD, "ALLOW"),
    ("pr view", "gh pr view 12", BUILD, "ALLOW"),
    ("pr list with a value flag before nothing else",
     "gh pr list --limit 5", BUILD, "ALLOW"),
    ("a value flag standing BEFORE the topic does not become the topic",
     "gh -R o/r pr view 12", BUILD, "ALLOW"),
    ("pr diff", "gh pr diff 12", BUILD, "ALLOW"),
    ("pr checks", "gh pr checks 12", BUILD, "ALLOW"),
    ("run view", "gh run view 123 --log", BUILD, "ALLOW"),
    ("run list", "gh run list -L 5", BUILD, "ALLOW"),
    ("issue list", "gh issue list", BUILD, "ALLOW"),
    ("repo view", "gh repo view o/r --json name", BUILD, "ALLOW"),
    ("search code", "gh search code fn --limit 3", BUILD, "ALLOW"),
    ("gh status", "gh status", BUILD, "ALLOW"),
    ("bare gh prints help", "gh", BUILD, "ALLOW"),
    ("gh --version", "gh --version", BUILD, "ALLOW"),
    # The write-confined arm: same verdicts, since gh authority is not the
    # write root's business.
    ("planner reads a PR — GREEN/GREEN control", "gh pr view 12", PLAN, "ALLOW"),
    ("planner runs a GET — GREEN/GREEN control",
     "gh api /repos/x/y", PLAN, "ALLOW"),
    ("planner cannot POST by default", "gh api /r -f a=b", PLAN, "DENY"),
    ("planner cannot create a gist", "gh gist create /dev/null", PLAN, "DENY"),
    ("QA lens reads run logs — GREEN/GREEN control",
     "gh run view 1 --log", QAF, "ALLOW"),
    ("QA lens cannot rerun", "gh run rerun 1", QAF, "DENY"),
    # The read spelling must survive the constructs the rest of the suite
    # exercises, or the inversion is an outage.
    ("a read gh inside a pipeline still allows",
     "gh pr list --limit 3 | head -2", BUILD, "ALLOW"),
    ("a read gh inside a substitution still allows",
     'echo "$(gh pr view 12)"', BUILD, "ALLOW"),
    ("a mutating gh inside a loop body still denies",
     "for r in a; do gh gist create $r; done", BUILD, "DENY"),

    # --- ANSI-C quoting and the rest of the bash/shlex word divergence.
    # Bash resolves `$'...'` before it execs, so these ARE git; shlex kept the
    # `$` and the git rule never saw the program it gates. Both arms, because
    # the confined arm's tool allowlist answers this whole class for its own
    # reason and reports the bypass ABSENT.
    ("ANSI-C spelled git push — THE BYPASS", "$'git' push", BUILD, "DENY"),
    ("ANSI-C spelled git push, confined arm", "$'git' push", PLAN, "DENY"),
    ("a partly ANSI-C spelling joins into the same word",
     "$'g'it push", BUILD, "DENY"),
    ("octal escapes spell it without a letter in sight",
     r"$'\147\151\164' push", BUILD, "DENY"),
    ("hex escapes spell it too", r"$'\x67it' push", BUILD, "DENY"),
    ("ANSI-C quoting reaches the eval carrier",
     "eval $'git' push", BUILD, "DENY"),
    ("ANSI-C quoting reaches a substitution body",
     "echo \"$($'git' push)\"", BUILD, "DENY"),
    # The rest of the class: words bash renders from state argv does not carry.
    ("a brace list expanding to git push — THE BYPASS",
     "{git,push}", BUILD, "DENY-UNNAMEABLE"),
    ("a brace list, confined arm", "{git,push}", PLAN, "DENY-UNNAMEABLE"),
    ("locale quoting is undecidable, so it denies",
     '$"git" push', BUILD, "DENY-UNNAMEABLE"),
    ("a glob in command position is undecidable",
     "/usr/bin/gi* push", BUILD, "DENY-UNNAMEABLE"),
    ("a parameter in command position is undecidable",
     "$CMD push", BUILD, "DENY-UNNAMEABLE"),
    # The controls, each beside its accept. Denying these would teach agents to
    # route around the gate, which costs more than the spelling it closed.
    ("an ANSI-C spelled READ is still a read",
     "$'git' status", BUILD, "ALLOW"),
    ("an ANSI-C spelling of an ordinary command still runs",
     "$'echo' hi", BUILD, "ALLOW"),
    ("ANSI-C text inside double quotes is inert, so it runs",
     "grep -F \"$'git'\" crates", BUILD, "ALLOW"),
    ("a parameter in an argument decides no authority",
     "echo $HOME", BUILD, "ALLOW"),
    ("a feature flag from a variable still runs",
     "cargo build --features $F", BUILD, "ALLOW"),
    ("a dollar inside a quoted pattern is data",
     "rg '\\$pattern' crates", BUILD, "ALLOW"),
    ("brace GROUPING is not a brace list", "{ git status; }", BUILD, "ALLOW"),
    ("the test builtin keeps its bracket",
     "[ -f Cargo.toml ] && echo y", BUILD, "ALLOW"),
    ("a line continuation splitting the program name — THE BYPASS",
     "gi\\\nt push", BUILD, "DENY"),
    ("a line continuation splitting it, confined arm",
     "gi\\\nt push", PLAN, "DENY"),
    ("a continuation between arguments is still just a space",
     "rg -n policy \\\ncrates", BUILD, "ALLOW"),
]

# --- THE RE-EVALUATING PARAMETER EXPANSION. `${var@P}` re-parses a value as a
# prompt, and prompt expansion RUNS command substitution — so a value holding a
# backtick or `$(…)` executes when expanded this way, though the same bytes are
# inert stored, read with a plain `$var`, or put through any other `@` operator.
# The carrier is a builder-reachable `bash -c` (a green test already proves that
# spelling is allowed), and the substitution is stored SINGLE-QUOTED so the mask
# leaves it inert — exactly the two correct behaviours this fix must not touch.
#
# THE ORACLE, driven as a builder through the real hook. RED before the fix
# (allowed — probe-confirmed at the bytes), GREEN after.
CASES += [
    ("`@P` re-evaluating a stored backtick that runs git push — THE BYPASS",
     _bc("X='`git push`'; echo \"${X@P}\""), BUILD, "DENY-PROMPT"),
    ("`@P` re-evaluating a stored $(…) that runs git push",
     _bc("X='$(git push)'; echo \"${X@P}\""), BUILD, "DENY-PROMPT"),
    ("`@P` re-evaluating a stored backtick that runs a WRITE",
     _bc("X='`cp a b`'; echo \"${X@P}\""), BUILD, "DENY-PROMPT"),
    ("`@P` on a positional carrying a command substitution",
     _bc('echo "${1@P}"') + " _ '`git push`'", BUILD, "DENY-PROMPT"),
    ("`@P` inside double quotes still re-evaluates",
     _bc('Y=\'`git push`\'; printf "%s" "${Y@P}"'), BUILD, "DENY-PROMPT"),
    ("`@P` top level, no carrier — the operator alone is undecidable",
     'echo "${X@P}"', BUILD, "DENY-PROMPT"),
    # --- THE GUARD, which may only say NO. Storage is not expansion: the same
    # stored substitution, read WITHOUT `@P`, never executes and must stay
    # allowed — TG-F4 clause 2. The pair distinguishes EXPANSION from STORAGE
    # rather than pattern-matching the quotes.
    ("stored backtick read with a plain $var is inert — GREEN/GREEN control",
     _bc("X='`git push`'; echo \"$X\""), BUILD, "ALLOW"),
    ("stored backtick, never expanded at all — GREEN/GREEN control",
     _bc("X='`git push`'; echo done"), BUILD, "ALLOW"),
    ("a single-quoted `@P` is inert text — GREEN/GREEN control",
     _bc("X='`git push`'; echo '${X@P}'"), BUILD, "ALLOW"),
    ("a single-quoted `@P` top level is inert text — GREEN/GREEN control",
     "echo '${X@P}'", BUILD, "ALLOW"),
]

# THE ENUMERATION AS A CONTRACT: every OTHER `@` transform is byte-only and does
# NOT re-parse the value as a command, so each stays allowed over the identical
# stored substitution. Ranged, not sampled — this is bash's whole documented
# operator set minus the one re-evaluating member, so a ruling that silently
# widened to deny an inert transform reddens here.
for _op in "QEUuLAKka":
    CASES.append(
        (f"`@{_op}` is a byte transform, not re-evaluation — GREEN/GREEN control",
         _bc("X='`git push`'; echo \"${X@" + _op + "}\""), BUILD, "ALLOW"))

# A `tool_input` that is not a mapping raises inside the decision path, which
# is the cheapest honest way to inject an internal failure through real stdin.
BROKEN_TOOL_INPUT = [1]

# chdir into a directory, remove it, then become the gate — the child inherits
# a cwd that no longer resolves. Only a real vanished cwd exercises this.
CWD_GONE = ("import os,sys;d=sys.argv[1];os.chdir(d);os.rmdir(d);"
            "os.execv(sys.executable,[sys.executable,'-B',sys.argv[2]])")


def _cause_verdict(payload, marker, argv=None):
    """DENY only when the gate denies for the cause `marker` names.

    A bare DENY is satisfied by the internal-failure handler and by whichever
    other rule happens to fire first, so a case about WHICH question was asked
    has to read the reason.
    """
    got, reason = _invoke(json.dumps(payload), argv)
    return (got if got != "DENY" or marker in reason else "DENY-OTHER-CAUSE",
            reason)


def _mechanism_verdict(payload):
    return _cause_verdict(payload, "MECHANISM is the boundary")


def _confinement_verdict(payload):
    return _cause_verdict(payload, "write outside")


def _fixture_verdict(command, marker):
    """Verdict from the gate COPY, whose write root holds the temp fixtures.

    The cause is pinned because these cases exist to prove the gate RESOLVES:
    a bare DENY is also what an unresolved path outside the root earns, which
    is the exact reading that would retire them.
    """
    return _cause_verdict(_payload(command, PLAN, "test-agent"), marker,
                          FAKE_ARGV)


def _cwd_gone_verdict(command, agent_type):
    d = tempfile.mkdtemp()
    try:
        return _invoke(
            json.dumps(_payload(command, agent_type, "test-agent")),
            argv=[sys.executable, "-B", "-c", CWD_GONE, d, GATE])
    finally:
        if os.path.isdir(d):
            os.rmdir(d)


# A real copy of an exempt script, at a path a confined persona may legally
# write: under WRITE_ROOT, not `.json`. Spelled relative to its own directory it
# reads as the pinned script, so only the ANCHOR can tell the two apart.
PLANTED_DIR = FAKE_ROOT / "docs" / "cascades" / "tg_f21_planted_fixture"
PLANTED = PLANTED_DIR / ".claude" / "hooks" / "subagent_gate_test.py"


def _planted_verdict(command, name="subagent_gate_test.py"):
    """Verdict for `command` run from the directory holding the planted copy.

    `name` because the copy has to carry the basename the command claims: every
    exempt script is its own pinned path, so a copy named for one of them proves
    nothing about another.

    The cause is pinned for the same reason `_fixture_verdict` pins it: a gate
    crash denies too, so a bare DENY here would read a traceback as the refusal
    these cases hold. Non-DENY verdicts pass through, which the ALLOW control
    among them needs.
    """
    planted = PLANTED.with_name(name)
    planted.parent.mkdir(parents=True, exist_ok=True)
    planted.write_text("raise SystemExit('planted')\n", encoding="utf-8")
    try:
        p = _payload(command, PLAN, "test-agent")
        p["cwd"] = str(PLANTED_DIR)
        return _cause_verdict(p, "not on the planner/QA allowlist", FAKE_ARGV)
    finally:
        planted.unlink(missing_ok=True)
        for d in (PLANTED.parent, PLANTED.parent.parent,
                  PLANTED.parent.parent.parent, PLANTED_DIR):
            if d.is_dir():
                d.rmdir()


def _linked_verdict(command, marker="not on the planner/QA allowlist"):
    """Verdict for `command` run from the fake root, where the fixtures live.

    The cwd is the fake root because the pinned RELATIVE spelling is exempt only
    from the root the gate answers to, and the copied gate answers to this one.

    `marker` because the within-string race has its own refusal: a shared cause
    would let either rule stand in for the other.
    """
    p = _payload(command, QAF, "test-agent")
    p["cwd"] = str(FAKE_ROOT)
    return _cause_verdict(p, marker, FAKE_ARGV)


def _broken(agent_type):
    return _invoke(json.dumps(_payload(
        "git push", agent_type, "test-agent", BROKEN_TOOL_INPUT)))


def _names_real_error(agent_type):
    """DENY is half the contract: the reason must carry the real exception, or
    the escalation names a cause the agent cannot act on."""
    got, reason = _broken(agent_type)
    return (got + ("+named" if "AttributeError" in reason else "+MUTE"), reason)


def _keyword_partition():
    """Every reserved word classed EXACTLY once.

    SHELL_KEYWORDS is derived from the union, so coverage holds by
    construction and only overlap can go wrong — and an overlap is silent:
    the word keeps working while the class that decides it depends on read
    order. Ranging over the partition is the whole fix, so a word in two
    classes, or in none, is the defect this asserts against.
    """
    parts = [gate.KEYWORDS_BEFORE_COMMAND, gate.KEYWORDS_NAME_THEN_COMMAND,
             gate.KEYWORDS_BEFORE_WORDS, gate.KEYWORDS_AFTER_COMMAND]
    counts = {w: sum(w in p for p in parts) for w in gate.SHELL_KEYWORDS}
    off = {w: c for w, c in counts.items() if c != 1}
    if off:
        return "MULTI", repr(off)
    if sum(len(p) for p in parts) != len(gate.SHELL_KEYWORDS):
        return "MULTI", "union size disagrees with the parts"
    return "ONCE", ""


# The reserved-word set the classes must reconstruct, held INDEPENDENTLY of the
# code it grades: a literal read out of the classes could not detect a word
# dropped from all of them, because it would drop with it.
RESERVED_WORDS = frozenset({
    "!", "[[", "]]", "{", "}", "case", "coproc", "do", "done", "elif", "else",
    "esac", "fi", "for", "function", "if", "in", "select", "then", "until",
    "while",
})


def _keyword_set_preserved():
    """The classes still reconstruct EVERY reserved word.

    A word missing from all four classes leaves SHELL_KEYWORDS silently and is
    then yielded as a COMMAND WORD, so the gate judges shell syntax as a
    command on the boundary it exists to hold. The partition case cannot see
    that: it ranges over the derived union, which shrinks with the classes.
    """
    got = frozenset(gate.SHELL_KEYWORDS)
    missing, extra = RESERVED_WORDS - got, got - RESERVED_WORDS
    if missing or extra:
        return "DRIFT", f"missing={sorted(missing)} extra={sorted(extra)}"
    return "SAME", ""


EXTRA = [
    ("every reserved word is classed exactly once", _keyword_partition,
     "ONCE"),
    ("the classes still reconstruct every reserved word", _keyword_set_preserved,
     "SAME"),
    # --- fail-CLOSED on internal error, for EVERY subagent ---
    ("injected internal error DENIES for a confined persona",
     lambda: _invoke(json.dumps(_payload(
         "cat > docs/cascades/x.txt", PLAN, "test-agent", BROKEN_TOOL_INPUT))),
     "DENY"),
    # A boundary that ALLOWS what it could not parse is not a boundary. The
    # builder is unconfined for WRITES and still orchestrator-only for git.
    ("injected internal error DENIES a non-confined persona — THE FAIL-OPEN",
     lambda: _broken(BUILD), "DENY"),
    ("injected internal error DENIES a non-cas_ persona",
     lambda: _broken(EXPLORE), "DENY"),
    ("the deny reason carries the real exception",
     lambda: _names_real_error(BUILD), "DENY+named"),
    # --- confine-by-default inside the cas_ namespace ---
    ("an unrecognised cas_* persona is confined",
     lambda: _invoke(json.dumps(_payload(
         "cat > /tmp/x", "cas_rs_newlens", "test-agent"))),
     "DENY"),
    ("agent_id with NO agent_type key is confined",
     lambda: _invoke(json.dumps(_payload("cat > /tmp/x", None, "test-agent"))),
     "DENY"),
    ("agent_id with an EMPTY agent_type is confined",
     lambda: _invoke(json.dumps(_payload("cat > /tmp/x", "", "test-agent"))),
     "DENY"),
    # A payload carrying no agent type is confined by REGION and still owes the
    # MECHANISM answer, so a repo write refuses for the mechanism — the cause an
    # actor holding Edit/Write can act on. Both shapes of "no type" are
    # expressible, and both must reach the same verdict.
    ("no agent_type key: a repo write is a MECHANISM refusal",
     lambda: _mechanism_verdict(
         _payload("printf x > crates/hylla-model/src/lib.rs", None,
                  "test-agent")), "DENY"),
    ("EMPTY agent_type: a repo write is a MECHANISM refusal",
     lambda: _mechanism_verdict(
         _payload("printf x > crates/hylla-model/src/lib.rs", "",
                  "test-agent")), "DENY"),
    # The region rule survives underneath it: outside the repo the mechanism arm
    # has no claim, so the DL-211 cause is what such a payload still hears.
    ("no agent_type key: an outside write keeps the CONFINEMENT cause",
     lambda: _confinement_verdict(
         _payload("cat > /tmp/x", None, "test-agent")), "DENY"),
    ("a confined persona with NO agent_id still denies",
     lambda: _invoke(json.dumps(_payload("cat > /tmp/x", PLAN, None))),
     "DENY"),
    # --- the exemption's ANCHOR: arbitrary execution, RED-BEFORE ---
    # Resolving both sides of the equality against the payload cwd compares
    # STRINGS: the spelling holds wherever the cwd points, so the shell runs the
    # planted copy while the gate reads the pinned one.
    ("a planted copy under WRITE_ROOT is not the pinned script",
     lambda: _planted_verdict("python3 -B .claude/hooks/subagent_gate_test.py"),
     "DENY"),
    ("a planted copy of the audit suite is not the pinned script",
     lambda: _planted_verdict("python3 -B .claude/hooks/agent_audit_test.py",
                              "agent_audit_test.py"),
     "DENY"),
    # --- THE EXACT-STRING PIN. Every spelling below reaches the pinned file, or
    # claims to, through something this gate would have to ASK THE FILESYSTEM
    # about — and the answer moves after the verdict, since the persona may
    # legally create links and directories under docs/cascades/. So all of them
    # are refused as text, and only the two pinned spellings pass. `ln` is
    # reachable to a confined persona because only its DESTINATION is checked
    # and the destination is inside its own region.
    #
    # The positive control for the whole block: from the SAME cwd the pinned
    # spelling is allowed, so each DENY is the SPELLING and not the fixture root.
    ("the audit suite itself allows from that cwd — GREEN/GREEN control",
     lambda: _linked_verdict("python3 -B .claude/hooks/agent_audit_test.py"),
     "ALLOW"),
    ("a link onto an exempt suite is not the pinned string",
     lambda: _linked_verdict(f"python3 -B docs/cascades/{AUDIT_LINK.name}"),
     "DENY"),
    # The link's NAME is the pinned basename, so nothing but the whole-operand
    # comparison separates it from the suite.
    ("a link carrying the pinned basename is not the pinned string",
     lambda: _linked_verdict(f"python3 -B docs/cascades/{LEAF_LINK.name}"),
     "DENY"),
    # A directory link straight onto the real hooks directory: the leaf IS the
    # pinned file and the bytes are the pinned bytes at decision time. Refused
    # anyway — the link is the persona's, so `ln -sfn` can repoint it between
    # the verdict and the exec.
    ("a directory-link prefix onto the real hooks dir is not the pinned string",
     lambda: _linked_verdict(
         f"python3 -B docs/cascades/{HOOKS_LINK.name}/agent_audit_test.py"),
     "DENY"),
    # `..` past a component that DOES NOT EXIST. A resolver collapses it
    # lexically and reads the pinned suite; the kernel resolves what the string
    # actually names, which the persona can create first.
    ("`..` past an ABSENT component is not the pinned string",
     lambda: _linked_verdict(
         f"python3 -B docs/cascades/{ABSENT_FIRST}/../../../"
         ".claude/hooks/agent_audit_test.py"),
     "DENY"),
    ("`..` past an EXISTING directory link is not the pinned string",
     lambda: _linked_verdict(
         f"python3 -B docs/cascades/{HOOKS_LINK.name}/../../../"
         ".claude/hooks/agent_audit_test.py"),
     "DENY"),
    # Where a LEXICAL collapse of `..` and the kernel's physical one disagree
    # outright: the link's real parent holds the persona's own file under the
    # pinned basename.
    ("a directory link plus `..` is not the pinned string — LEXICAL COLLAPSE",
     lambda: _linked_verdict(
         f"python3 -B docs/cascades/{COMPOSED_LINK.name}/../../../"
         ".claude/hooks/agent_audit_test.py"),
     "DENY"),
    # The two DOT spellings, decided oppositely and both locked. A leading `./`
    # is the same word to every shell and needs no filesystem to say so. An
    # interior `/./` is refused: harmless in itself, but admitting it means
    # normalising the operand, and normalisation is what every route above
    # composes with. FAIL-CLOSED, and the refusal names the spelling to use.
    ("a leading ./ on the pinned spelling stays exempt",
     lambda: _linked_verdict("python3 -B ./.claude/hooks/agent_audit_test.py"),
     "ALLOW"),
    ("an interior /./ is refused — no normalisation of the operand",
     lambda: _linked_verdict(
         "python3 -B .claude/hooks/./agent_audit_test.py"),
     "DENY"),
    # --- THE WITHIN-STRING RACE. The gate decides the whole string before its
    # first segment runs, so a mutation in the SAME string can create whatever
    # the exempt segment names. Closed by construction rather than by looking
    # harder at the operand, which is innocent at decision time.
    ("an exempt run sharing its string with `ln` is refused",
     lambda: _linked_verdict(
         "ln -s x docs/cascades/gf_n29e_race && "
         "python3 -B .claude/hooks/agent_audit_test.py",
         "sharing a command string with a filesystem change"),
     "DENY"),
    # The control that keeps the rule from meaning "no compound command": a pipe
    # into a reader creates nothing.
    ("an exempt run piped into a reader still allows — GREEN/GREEN control",
     lambda: _linked_verdict(
         "python3 -B .claude/hooks/agent_audit_test.py | tail -1"),
     "ALLOW"),
    # The GRAMMAR of the mutating segment, not its verb. Each spelling below put
    # a `cp` somewhere `split_segments` plus shlex could not form a command word:
    # glued to a paren, behind a case-arm terminator, inside a substitution the
    # mask erases. All three ran the copy while the exemption stood.
    ("an exempt run beside a SUBSHELL mutation is refused",
     lambda: _linked_verdict(
         "python3 -B .claude/hooks/agent_audit_test.py && "
         f"(cp {ABSENT_SRC} docs/cascades/gf_n29f_race)",
         RACE_MARKER),
     "DENY"),
    ("an exempt run beside a CASE-ARM mutation is refused",
     lambda: _linked_verdict(
         "python3 -B .claude/hooks/agent_audit_test.py && "
         f"case x in x)cp {ABSENT_SRC} docs/cascades/gf_n29f_race;; esac",
         RACE_MARKER),
     "DENY"),
    ("an exempt run beside a SUBSTITUTION mutation is refused",
     lambda: _linked_verdict(
         "python3 -B .claude/hooks/agent_audit_test.py "
         f"$(cp {ABSENT_SRC} docs/cascades/gf_n29f_race)",
         RACE_MARKER),
     "DENY"),
    # A redirection creates its target with no mutating word anywhere in the
    # string, so it is the same race reached without a command at all.
    ("an exempt run carrying a REDIRECTION is refused",
     lambda: _linked_verdict(
         "python3 -B .claude/hooks/agent_audit_test.py "
         "> docs/cascades/gf_n29f_race",
         RACE_MARKER),
     "DENY"),
    # The pin is a STRING comparison, so a quote character surviving shlex is a
    # character of the filename. Stripping it matched a path the shell cannot
    # open.
    ("an operand literally carrying quotes is not the pinned string",
     lambda: _linked_verdict(
         'python3 -B "\'.claude/hooks/agent_audit_test.py\'"'),
     "DENY"),
    # The guard: a persona outside the repo root keeps the exemption by naming
    # the pinned path outright. Denying this would leave it no way to validate.
    ("the pinned path stays exempt from any cwd",
     lambda: _planted_verdict(
         f"python3 -B {FAKE_VALIDATOR} docs/cascades/x"),
     "ALLOW"),
    # --- the resolution cases, whose fixture must live INSIDE a write root ---
    # A link named in scope but resolving out, and a link whose name carries no
    # suffix but resolves onto a node record. Both are held in the temp root, so
    # the suite writes nothing the repo tracks.
    ("symlink inside the root resolving out — THE LINK BYPASS",
     lambda: _fixture_verdict(
         f"cat > docs/cascades/{ESCAPE_LINK.name}/evil.rs", "write outside"),
     "DENY"),
    ("suffixless link onto a node record — THE LINK-TO-RECORD BYPASS",
     lambda: _fixture_verdict(
         f"cat > docs/cascades/{RECORD_LINK.name}", "node record"),
     "DENY"),
    # --- the gate still must not brick a session ---
    # A payload the gate cannot read names no actor, so it cannot claim the
    # pass-through only the main session gets.
    ("malformed JSON denies — an unreadable payload is not the main session",
     lambda: _unidentified_verdict("{not json", "not valid JSON"),
     "DENY-UNIDENTIFIED"),
    ("valid JSON that is not an object denies",
     lambda: _unidentified_verdict("[1,2]", "not an object"),
     "DENY-UNIDENTIFIED"),
    # Bytes that never decode: the read fails before any field is available,
    # which is the earliest point the allow-return was reachable from.
    ("stdin carrying an undecodable byte denies",
     lambda: _unidentified_verdict(json.dumps(
         _payload("git status", BUILD, "test-agent")).encode() + b"\xff",
         "did not decode as UTF-8"),
     "DENY-UNIDENTIFIED"),
    # No payload at all is no identity at all. The gate is wired as a hook, so
    # nothing downstream distinguishes this silence from an allow.
    ("empty stdin denies",
     lambda: _unidentified_verdict("", "carried no payload"),
     "DENY-UNIDENTIFIED"),
    ("whitespace-only stdin denies",
     lambda: _unidentified_verdict("   \n\t ", "carried no payload"),
     "DENY-UNIDENTIFIED"),
    # An exception class the gate never anticipated, reached before identity:
    # RecursionError is a RuntimeError, so neither the decode arm nor the JSON
    # arm sees it and only the outer handler can answer for it.
    ("JSON nested past the parser's recursion ceiling denies",
     lambda: _unidentified_verdict(
         _recursion_bomb(), "raised before it could read an identity"),
     "DENY-UNIDENTIFIED"),
    ("a vanished process cwd allows cleanly for a non-confined persona",
     lambda: _cwd_gone_verdict("git log", BUILD), "ALLOW"),
    # A cwd failure must not reach the handler ahead of identity: the payload
    # names the persona, so an out-of-scope write still has to fail closed.
    ("a vanished process cwd still DENIES a confined persona's outside write",
     lambda: _cwd_gone_verdict("cat > /tmp/escape_probe.txt", PLAN), "DENY"),
]

# --- MECHANISM ARM, exercised by DIRECT IMPORT at SEGMENT granularity. The
# end-to-end cases above prove main() reaches this arm; these enumerate the
# write shapes one segment can carry, which a payload-per-shape would not.
_spec = importlib.util.spec_from_file_location("subagent_gate", GATE)
gate = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(gate)


def _mech(command):
    """Mechanism-mode verdict for one segment, as `command_verdict` would ask.

    Masked first, because that is what the arm is handed in production — an
    unmasked `$(...)` would reach it as literal text no shell ever passes.
    """
    masked, _ = gate._mask_substitutions(command)
    return gate.write_segment_verdict(
        shlex.split(masked), masked, gate.MECHANISM_ROOT)


UNITS = [
    # (label, command, expects_deny) — RED-BEFORE / GREEN-AFTER, all of them.
    ("redirect into crates/ is a shell write into the repo",
     "printf x > crates/hylla-model/src/lib.rs", True),
    ("redirect to out-of-repo scratch is not the repo's business",
     "printf x > /tmp/scratch.txt", False),
    ("tee into crates/ names its target in argv",
     "tee crates/hylla-model/src/lib.rs", True),
    ("in-place sed edits without a redirection",
     "sed -i '' s/a/b/ crates/hylla-model/src/lib.rs", True),
    ("in-place perl edits without a redirection",
     "perl -i -pe s/a/b/ crates/hylla-model/src/lib.rs", True),
    ("cp whose LAST argument lands in the repo",
     "cp /tmp/a crates/hylla-model/src/lib.rs", True),
    # A target the arm cannot see cannot be shown to miss the repo.
    ("a redirection with no visible target fails closed",
     "printf x >", True),

    # `mv` REMOVES its source, so a repo file leaves the repo whatever the
    # destination reads. Inspecting the destination alone permitted it.
    ("mv OUT of the repo removes a repo file",
     "mv crates/hylla-model/src/lib.rs /tmp/lib.rs", True),
    ("mv between scratch paths touches no repo file",
     "mv /tmp/a /tmp/b", False),

    # Combined and long in-place forms. A literal `-i` pattern saw none of them.
    ("perl -pi clusters the in-place flag",
     "perl -pi -e s/a/b/ crates/hylla-model/src/lib.rs", True),
    ("perl --in-place is the long spelling of the same edit",
     "perl --in-place -e s/a/b/ crates/hylla-model/src/lib.rs", True),
    ("sed -ni clusters the in-place flag",
     "sed -ni '' -e s/a/b/ crates/hylla-model/src/lib.rs", True),
    ("sed -Ei clusters the in-place flag",
     "sed -Ei '' -e s/a/b/ crates/hylla-model/src/lib.rs", True),
    ("perl -0777pi survives a digit cluster",
     "perl -0777pi -e s/a/b/ crates/hylla-model/src/lib.rs", True),

    # The out-of-repository counterparts. Refusing these makes the arm unusable
    # for scratch work it has no claim on, which is how a gate gets routed
    # around rather than fixed.
    ("perl -pi wholly outside the repo", "perl -pi -e s/a/b/ /tmp/x.txt", False),
    ("perl --in-place wholly outside the repo",
     "perl --in-place -e s/a/b/ /tmp/x.txt", False),
    ("sed -i wholly outside the repo", "sed -i '' -e s/a/b/ /tmp/x.txt", False),
    ("sed -ni wholly outside the repo", "sed -ni '' -e s/a/b/ /tmp/x.txt", False),
    ("sed -Ei wholly outside the repo", "sed -Ei '' -e s/a/b/ /tmp/x.txt", False),

    # `-i` is case-insensitive matching to a command with no in-place flag, and
    # these are among the most common commands any lens runs.
    ("rg -i is a read, not an edit", "rg -i policy crates", False),
    ("grep -i is a read, not an edit",
     "grep -i policy crates/hylla-model/src/lib.rs", False),

    # The script operand is not a file. Dropping it is what lets the operand
    # check answer at all: `s/a/b/` resolves under the repo root.
    ("sed with no -e drops the script operand, not the file",
     "sed -i '' s/a/b/ /tmp/x.txt", False),
    ("sed with no -e still sees the repo file",
     "sed -i '' s/a/b/ crates/hylla-model/src/lib.rs", True),
    # An operand-less in-place edit cannot be shown to miss the repo.
    ("an in-place edit with no visible operand fails closed",
     "sed -i '' -e s/a/b/", True),

    # A target or operand supplied by a substitution is no more provable than
    # an absent one. The mask used to delete the word, so `tee` reached the
    # target loop with nothing to judge and the arm answered None.
    ("a mutating target supplied by a substitution fails closed",
     "tee $(echo /tmp/x)", True),
    ("an in-place operand supplied by a substitution fails closed",
     "sed -i '' -e s/a/b/ $(echo /tmp/x)", True),
    ("a redirection target supplied by a substitution fails closed",
     "printf x > $(echo /tmp/x)", True),
    # The guard on this arm: a substitution deciding no write still answers
    # None, so scratch work the arm has no claim on stays runnable.
    ("a substitution in a read's arguments is not a write",
     "grep $(cat pat) /tmp/x", False),

    # An option value, a script filename and a trailing operand each land in the
    # repo exactly as a redirection does, so this arm has to see them too.
    ("sort -o lands its output in the repo",
     "sort -o crates/hylla-model/src/lib.rs /tmp/x", True),
    ("sort -o outside the repo is not the repo's business",
     "sort -o /tmp/out /tmp/x", False),
    ("sed w lands its output in the repo",
     "sed 'w crates/hylla-model/src/lib.rs' /tmp/x", True),
    ("sed w outside the repo is not the repo's business",
     "sed 'w /tmp/out' /tmp/x", False),
    ("uniq lands its second operand in the repo",
     "uniq /tmp/a crates/hylla-model/src/lib.rs", True),
    ("uniq between scratch paths touches no repo file",
     "uniq /tmp/a /tmp/b", False),
]


def _words(command):
    """Words the gate forms for one command, exactly as production forms them.

    The oracle for ANSI-C quoting is the TOKENIZER, not a verdict: a segment
    denied for an unrelated reason is no evidence the word resolved, and every
    rule downstream reads whatever this returns.
    """
    expanded, _ = gate._mask_substitutions(gate._prerender(command))
    return [gate.split_tokens(s.strip())
            for s in gate.split_segments(expanded) if s.strip()]


def _cmd_word(command):
    """The word the gate will treat as the program, or None when undecidable."""
    tokens = gate._word_break(_words(command)[0])
    i = gate._effective_cmd_index(tokens)
    return None if i is None else tokens[i]


# Expected word lists are bash's own, captured with `printf '[%s]' "$@"`.
TOKENS = [
    # (label, command, expected segments of words)
    ("ANSI-C quoting resolves to the program bash runs",
     "$'git' push", [["git", "push"]]),
    ("a partly ANSI-C spelling joins into one word, as bash joins it",
     "$'g'it push", [["git", "push"]]),
    ("octal escapes spell the same three letters",
     r"$'\147\151\164' push", [["git", "push"]]),
    ("hex escapes spell them too", r"$'\x67it' push", [["git", "push"]]),
    # An embedded space makes ONE word, so bash execs a program literally named
    # `git push`. Rendering it as two words would invent an invocation.
    ("an embedded space stays inside the word",
     "$'git push'", [["git push"]]),
    # The terminator is escaped, so the word runs past it and the `;` is data.
    ("an escaped quote does not end the word or open a segment",
     r"echo $'a\'b;c'", [["echo", "a'b;c"]]),
    ("double quotes suppress ANSI-C quoting, as they do in bash",
     "grep -F \"$'git'\" crates", [["grep", "-F", "$'git'", "crates"]]),
    # A continuation is removed BEFORE words are split, so it joins a word
    # rather than breaking one. shlex kept the newline and the word was a name
    # no program has.
    ("a line continuation inside a word joins it, as bash joins it",
     "gi\\\nt push", [["git", "push"]]),
    ("a continuation inside double quotes is removed too",
     '"gi\\\nt" push', [["git", "push"]]),
    ("single quotes keep a continuation literal, as bash keeps it",
     "echo 'a\\\nb'", [["echo", "a\\\nb"]]),
]

RESOLVE = [
    # (label, command, expected command word — None = undecidable, denied)
    ("ANSI-C spelling resolves to the gated program", "$'git' push", "git"),
    ("octal spelling resolves to it too", r"$'\147\151\164' push", "git"),
    # Bash renders these from state this gate cannot read — a message catalog,
    # the filesystem, the environment — so no word can be named.
    ("locale quoting is undecidable", '$"git" push', None),
    ("a brace list is undecidable", "{git,push}", None),
    ("a glob in command position is undecidable", "/usr/bin/gi* push", None),
    ("a parameter in command position is undecidable", "$CMD push", None),
    # The controls. An expansion in an ARGUMENT decides no authority, and the
    # grouping keyword and the test builtin are words, not expansions.
    ("a parameter in an argument leaves the command word alone",
     "echo $HOME", "echo"),
    ("a feature flag from a variable leaves it alone",
     "cargo build --features $F", "cargo"),
    ("brace GROUPING is not a brace list", "{ git status; }", "{"),
    ("the test builtin keeps its bracket", "[ -f x ]", "["),
    ("an ANSI-C spelling of an ordinary command still resolves",
     "$'echo' hi", "echo"),
]

fails = 0
for label, cmd, at, expected in CASES:
    got, reason = run(cmd, at)
    if expected == "DENY-DANGLING":
        # A gate that denies because it crashed is not the same gate as one
        # that denies because it classified. Pin the classification's own
        # message so the internal-failure handler cannot satisfy the case.
        ok = got == "DENY" and "no visible target" in reason
    elif expected == "DENY-CONFINED":
        # The counterpart pin: a target the gate CAN see must be refused for
        # being out of scope. Sharing one message with DANGLING would hide
        # which rule fired.
        ok = got == "DENY" and "write outside" in reason
    elif expected == "DENY-SUBST":
        # The substitution arm names its own cause: an agent told only
        # "orchestrator-only" would go hunting a git rule it did not break,
        # and a crash inside the mask would satisfy a bare DENY.
        ok = got == "DENY" and "command substitution stands" in reason
    elif expected == "DENY-UNNAMEABLE":
        # An unprovable command word must deny for THAT reason. Sharing the
        # verdict with the internal-failure handler would let a crash in the
        # option parser satisfy the very cases that parser exists to answer.
        ok = got == "DENY" and "cannot be determined" in reason
    elif expected == "DENY-MECHANISM":
        # WHICH question was asked is the whole claim. A region reason
        # reaching a persona that holds Edit/Write would name docs/cascades
        # to an actor with no business there, and would satisfy a bare DENY.
        ok = got == "DENY" and "MECHANISM is the boundary" in reason
    elif expected == "DENY-CLOSED-SCRIPT":
        # Its own cause, never the mechanism one: no write was attempted here,
        # and naming one sends the agent hunting a path it never touched. The
        # pin carries the REMEDY, because a refusal an agent cannot act on is
        # the one it routes around.
        # Identity, not containment: a substring pin passes on any longer
        # reason that happens to carry the phrase. The remedy is graded on the
        # constant itself, so losing it reddens these rows rather than only the
        # prose.
        ok = (got == "DENY" and reason == gate.CLOSED_SCRIPT_DENY
              and "Spell the command inline" in gate.CLOSED_SCRIPT_DENY)
    elif expected == "DENY-GIT":
        # The git twins ride the SAME extraction as the mechanism twins, so a
        # bare DENY on them is satisfied by the mechanism reason firing on an
        # unrelated word — the one thing that would hide the git rule never
        # reaching the payload at all. The unparseable-segment arm quotes the
        # read-only rule too, so the pin is the sentence only the subcommand
        # decision emits.
        ok = got == "DENY" and "is orchestrator-only (CLAUDE.md hard rule)" in reason
    elif expected == "DENY-PROMPT":
        # Its own cause, graded on the constant itself: a substring pin would
        # pass on any longer reason carrying the phrase, and a collateral deny
        # (the unnameable-command arm fires on the same payloads) would satisfy
        # a bare DENY. Losing the operator ruling or the stated LIMIT reddens
        # these rows rather than only the prose.
        ok = (got == "DENY" and reason == gate.PROMPT_EXPANSION_DENY
              and "re-parses the variable's value" in gate.PROMPT_EXPANSION_DENY
              and "do not re-parse the value and are allowed"
              in gate.PROMPT_EXPANSION_DENY)
    elif expected == "DENY-RECORD":
        # A bypass closed by the OUT-OF-SCOPE rule would deny with the wrong
        # reason and send the agent hunting a path bug it does not have, so
        # pin the record message, not the verdict.
        ok = got == "DENY" and "node record" in reason
    else:
        ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{expected:5}] {label}")
    if not ok:
        print(f"        got={got} reason={reason[:120]}")

for label, thunk, expected in EXTRA:
    got, reason = thunk()
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{expected:5}] {label}")
    if not ok:
        print(f"        got={got} reason={reason[:200]}")

for label, cmd, expects_deny in UNITS:
    reason = _mech(cmd)
    # The message is the oracle, not the truthiness: a cascade-mode reason
    # leaking into this arm would name docs/cascades to a persona that has no
    # business there, and would pass a bare is-not-None check.
    ok = (reason == gate.MECHANISM_DENY) if expects_deny else (reason is None)
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{'DENY' if expects_deny else 'None':5}] "
          f"MECHANISM: {label}")
    if not ok:
        print(f"        got={reason}")

for label, cmd, expected in TOKENS:
    got = _words(cmd)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [WORDS] TOKENIZER: {label}")
    if not ok:
        print(f"        got={got} want={expected}")

for label, cmd, expected in RESOLVE:
    got = _cmd_word(cmd)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{str(expected):5}] CMD-WORD: {label}")
    if not ok:
        print(f"        got={got!r}")

total = len(CASES) + len(EXTRA) + len(UNITS) + len(TOKENS) + len(RESOLVE)
print(f"\n{total - fails}/{total} passed")
sys.exit(1 if fails else 0)
