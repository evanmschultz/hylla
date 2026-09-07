# Cascade node records — the format

> Authority: `docs/CASCADE_METHODOLOGY.md` §4.5 (fields), §4.6 (QA authoring), §12 (state).
> This file says only HOW the records are stored. It adds no rules.

## Layout

```
docs/cascades/<cascade-id>/
  cascade.json          the root node
  <node-id>.json        one file per node — planners, droplets, QA, probes, confluences
```

**ONE FILE PER NODE. There is NO shared index file.** Two reasons, both measured:
a single global index is merge-hostile under §2.1 worktree lanes (every node touch conflicts), and
in the prior-art system we surveyed the global index was the fatal defect — its only rebuild path
was lossy and its most recent commit is a hand-restore of records that rebuild destroyed.
**The directory listing IS the index.** `ls` enumerates; `jq` reads; nothing to corrupt.

## Directory naming, and the rule that a record is NEVER deleted

**A cascade directory is `NN-YYYY-MM-DD-<name>`.** The index starts at `00` and increments by one in
creation order; the date is the cascade's first commit. Index FIRST so a plain `ls` sorts into the
order the work actually happened, which is what an audit reads.

    00-2026-08-09-pdfcaps      04-2026-08-24-doc-consol   08-2026-08-24-seal-migrate
    01-2026-08-09-t0-eviction  05-2026-08-24-tooling      09-2026-08-25-toolgate
    02-2026-08-09-demo-flag    06-2026-08-24-gate-fix
    03-2026-08-10-emb-batch    07-2026-08-24-seal-enforce

**The `cascade` FIELD inside a record keeps the short name** (`pdfcaps`, not
`00-2026-08-09-pdfcaps`). The field says WHICH cascade; the directory adds ordering metadata for
auditing. Node ids use the same short prefixes (`PC-`, `SE-`, `TG-`), and coupling them to a
directory name would mean renaming every id to add a cascade.

### NEVER DELETE A NODE RECORD

**Not when a droplet is split, not when a plan is superseded, not to make a tree look clean.** The
records ARE the audit trail: what was planned, what QA refuted, what was re-scoped and why. `git log`
holds the bytes but not the shape — a reader auditing a decision needs the records sitting where the
decision was made, not reconstructed from sixteen separate deleting commits.

When a record stops being live, **move it to `<cascade>/superseded/`**. The checker globs `*.json`
NON-RECURSIVELY (`check_nodes.py:87`), so a subdirectory removes a record from validation while
leaving it in place for audit. Same mechanism serves `deferred/` for work ruled out of scope.

**THIS IS A BYPASS OF EVERY STRUCTURAL RULE AND IT IS BOUNDED BY DISCIPLINE ALONE.** A record that
cannot pass a check is one `mv` from never being checked again, and nothing counts what is down
there. Measured: **11 subdirectories holding 76 records outside all validation**, including an entire
cascade ROOT (`04-2026-08-24-doc-consol/superseded/cascade.json`) and a BARRIER
(`.../superseded/DC-SEAL.json`). Two rules, both on the mover:
1. **Move only a record a RULING retired** — superseded by a scanned replacement, or ruled out of
   scope. NEVER one that is merely RED. A red record is fixed in place or left red; `failed` is a
   first-class visible state (§8) and is the correct home for dead work that stays in validation.
   A record withdrawn by ruling with NO replacement stays IN PLACE (ruling R55-a).
2. **A move is a NODE OPERATION, not a file operation.** Every live record naming the moved id in
   `blocked_by` is repointed onto its replacement FIRST, or the cascade reports DANGLING.

**Never re-kind a record to dodge a rule.** Changing `kind` so a checker stops seeing it is the
mis-kinding bypass inventoried in `docs/DEFERRED.md` AF38(c), and it destroys the audit value the
record exists for. Move it or leave it; do not disguise it.

### Old paths in the append-only record stay old

`docs/MVP_DECISIONS_LOG.md` cites pre-rename paths and **is deliberately left alone**. It is
append-only, and some of those citations quote commands that were actually executed — rewriting them
to match a later rename would make a truthful record false. Map an old path to its current directory
with the table above.

## Node record

One JSON object per file. Unknown keys are a validation error, not a warning — fail loud.

```json
{
  "id": "T0-D1",
  "cascade": "t0-eviction",
  "parent": "T0",
  "structural_type": "drop",
  "kind": "plan",
  "lens": null,
  "title": "Eviction reaches locator-less rows",
  "objective": "One line: what changes and why.",
  "status": "pending",
  "risky": true,
  "blocked_by": ["T0-FORK", "T0-B0"],
  "paths": ["crates/hylla-storage-libsql/src/apply.rs"],
  "crates": ["hylla-storage-libsql"],
  "acceptance": [
    "Falsifiable clause. A clause with no failing case is not acceptance."
  ],
  "context_blocks": [
    { "kind": "code", "ref": "crates/hylla-storage-libsql/src/apply.rs:1613-1616",
      "importance": "primary", "anchor_state": "existing", "label": "the eviction predicate" }
  ],
  "sizing": { "prod_symbols": 1, "prod_loc": 40, "test_loc": 55, "prod_files": 1 },
  "sizing_rederived": [
    { "ts": "2026-08-28", "by": "build-qa-proof", "basis": "re-derived from the commit diff",
      "derived": { "prod_symbols": 4, "prod_loc": 51, "test_loc": 80, "prod_files": 1 },
      "drift": { "prod_symbols": { "recorded": 3, "measured": 4 } } }
  ],
  "validation_plan": ["CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-storage-libsql -E 'test(evict)'"],
  "unknowns": [],
  "seams": [
    { "producer_ref": "crates/hylla-workflow/src/engine.rs:960",
      "consumer_ref": "crates/hylla-harness/src/workflow.rs:257",
      "wire_ref": "crates/hylla-runtime/src/routes.rs:52",
      "note": "engine → spawner; routes is where they must meet" }
  ],
  "require_children_complete": true,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

### Field notes

- **`id`** — prefixed per cascade, unique across the WHOLE `docs/cascades/` tree. Filename is
  `<id>.json`, so the filesystem enforces uniqueness within a cascade and the prefix enforces it
  across cascades.
- **`status`** — `pending | in_progress | complete | failed | blocked`. `failed` is first-class and
  stays visible in position (§8).
- **`blocked_by`** — the ONLY ordering primitive (§7). Every id must resolve to a node file SOMEWHERE
  under `docs/cascades/`. Same-cascade is the common case. **A CROSS-CASCADE id is LEGAL**: real
  dependencies cross cascades and the corpus carries such edges today. An id resolving NOWHERE in the
  tree is DANGLING and is a defect. The single-directory checker cannot tell the two apart and reports
  both, so a per-directory dead-edge count INFLATES by the number of cross-cascade edges. The tree-wide
  classifier is what distinguishes them. Nesting expresses containment, NEVER order.
- **`acceptance`** — falsifiable clauses; a clause with no failing case is not acceptance.
  **A clause asserting a UNIVERSAL carries a STATED COVERAGE LIMIT naming the shapes it does not
  reach; a limit that is FALSE is the same defect as no limit.** The limit is what a lens grades
  against, so an absent one leaves the clause ungradeable and a generous one survives a round
  BECAUSE the disclaimer makes the claim look already-qualified. Prefer UNCONSTRUCTIBLE over
  RANGING over ENUMERATING (`docs/CASCADE_METHODOLOGY.md` §2.9); a sample honestly labelled a GUARD
  is legal, a sample described as an oracle is not.
- **`context_blocks[].ref`** — `path:line` or `path:line-line`.
  **`anchor_state` is REQUIRED on every block: `"existing"` or `"new"`.** `"existing"` MUST resolve
  against real bytes; the checker enforces it. Never encode this in prose — the first planner under
  a prose marker wrote an ASCII variant and the validator, which read no labels, passed it (§11.1b).
- **`sizing_rederived`** — append-only, written ONLY by `node.py sizing`. QA's measured value lands
  BESIDE the planner's, never over it: the disagreement is the signal a silent overwrite would erase.
  Each entry carries the measuring lens, its basis, the derived block, and a `drift` map naming every
  field that moved. `node.py sizing` also prints a `SIZE-SMELL` line — explicitly not a refusal —
  when a count is large enough that the planner owes a written reviewability argument (DL-242).
- **`sizing`** — planner-authored, plan-QA and build-QA re-derive. The builder never writes it
  (DL-152).
- **`unknowns`** — empty array legal; **key absent is a validation error** (§12).
- **`seams`** — integration points the plan wires into (§5.5). Each entry needs all three of
  `producer_ref` (emits), `consumer_ref` (receives) and `wire_ref` (the line that must join them),
  each `path:line` resolving against real bytes; `note` is optional. Empty array legal, key absent
  is an error. `wire_ref` is the anchor the seam-deferral hunt reads around — without it "~30 lines
  either side of the wire point" has no wire point, and the first planner under that wording ran
  whole-tree `rg` scans instead.
- **`parent`** — tree shape ONLY, never ordering and never verification. **On a `qa-*` node the
  parent is the TARGET'S parent — the twin is its target's SIBLING** (`null` when the target is a
  cascade root). **A `qa-*` node's `parent` must NEVER appear in its own `blocked_by`**: that pairing
  makes §7 and §8 close into a cycle no twin can escape (§5.3). A wrong one is REPAIRED in place
  with `set --field parent` (guards below), never by destroying and re-minting the record.
- **`target_id`** — the id of the node this one verifies. **REQUIRED and enforced on `qa-*` kinds.**
  On `probe` nodes it is OPTIONAL and unenforced: a probe that tests one node should set it, but a
  cascade-level probe answering a question no single node owns legitimately leaves it `null`
  (`T0-P0`/`P1`/`P2` do). Null on everything else.
- **`qa_phase`** — QA nodes only: `"plan"` or `"build"`. **A planner node gets FOUR QA nodes over
  its lifetime** — plan-QA twins (§5.3) and build-QA twins (§5.2) — so ids are
  `<target>-plan-qa-{proof,falsification}` and `<target>-build-qa-{proof,falsification}`.
  A phase-less id collides the two pairs and silently loses one.
- **`comments[]`** — append-only `{ts, author, body}`. Where failure reasons, blocked reports and
  `BLOCKED-by-sibling-WIP` land. **Append; never rewrite a prior entry.**
- **`outcome`** — set at close: `{verdict, evidence[], ts}`. Null while open.

### Which fields a writer can still reach after `create`

`node.py` is the ONLY write path and it is FIELD-LEVEL — a field no subcommand exposes is
unreachable rather than merely forbidden. What it can reach:

| field(s) | subcommand |
|---|---|
| `status` `title` `objective` `risky` `require_children_complete` | `set` |
| `parent` | `set` — REPAIRABLE IN PLACE, and the only settable field whose bad value corrupts the SHAPE of the tree rather than the contents of one node, so it alone is GUARDED: a parent naming no node in that cascade directory, a node made its own parent, and a CYCLE AT ANY DEPTH are each REFUSED, leaving the record byte-identical. NULL is `--null`, a flag and not a sentinel value, because every sentinel string is also a legal node id |
| `acceptance` `validation_plan` `paths` `crates` `context_blocks` | `replace` — whole list, one verbatim `--value` per element. Refuses an EMPTY result: blanking a list is the defect this verb repairs, not a use of it |
| `context_blocks` | ALSO `anchor` — re-anchoring the same `ref` REPLACES that block by REF EQUALITY, so `anchor` can add or re-point but can NEVER DROP one. `replace` is what retracts a whole set |
| `blocked_by` | `block` / `unblock`, ONE edge per call |
| `sizing_rederived` | `sizing`, append-only BESIDE `sizing` — the disagreement is the signal |
| `comments` | `comment`, append-only |
| `outcome` + terminal `status` | `outcome`, written ONCE |

**`seams`, `unknowns` and `sizing` are CREATE-ONLY.** A record that got
one wrong cannot be repaired through the sanctioned path — and `create` refuses a duplicate id, so
there is no second chance. Record the correction as a `comment` whose body carries the literal string
`OWED NON-WRITABLE FIELD EDIT` plus the EXACT replacement text; `check_nodes.py` raises an ADVISORY
for every such comment still unstruck, and the orchestrator appends `APPLIED BY ORCHESTRATOR` once
applied. **The literal spelling matters** — the advisory matches on those exact words, so a lowercase
paraphrase is invisible to the check meant to surface it.

## Who writes what

| actor | may write |
|---|---|
| planner | its CHILDREN's records (§4.5 fields). **Never its own QA nodes** (§4.6) |
| orchestrator / QA-authoring pass | QA node records, independently, from the target's own record |
| builder | `comments[]` and `outcome` on ITS OWN node. Never `sizing`, never another node |
| QA lanes | `comments[]` and `outcome` on the node they verify |
| orchestrator | anything; owns the tree |

**✅ NOW HOOK-ENFORCED — DL-211's owed fix landed 2026-08-09, and PROVEN LIVE.**
The history matters: planner and QA personas hold **no `Write`/`Edit` tool but DO hold `Bash`**, and
`subagent_gate.py` used to inspect Bash for git only, so every non-git command was allowed. The
`pdfcaps` planner wrote all 11 node records through the shell. The absent `Write` tool was never a
boundary.

`.claude/hooks/subagent_gate.py` now confines the six planner/QA personas
(`WRITE_CONFINED_AGENTS`) to writes under `docs/cascades/`: redirection targets, mutating commands
(`cp/mv/rm/tee/sed -i/…`) and their path arguments are checked; interpreters are refused EXCEPT
the ONE pinned validator path (DL-216), so an agent cannot script around it — authoring a script is
itself a gated write, and a COPY of the validator will not satisfy the exemption. An **unparseable
segment, or a redirect whose target is not visible, fails CLOSED**. It is deliberately NOT a `>`/`tee` verb denylist; HYLLA.md §1
records why deny-by-name is not a boundary.

**Evidence, both halves.** `.claude/hooks/subagent_gate_test.py` — **40 cases, all asserted**,
covering the escape paths in BOTH spaced (`> path`) and attached (`>path`, `>>path`, `N>path`,
`>|path`) form, the validator exemption and five ways of trying to widen it, the legitimate write,
reads still working, non-confined personas keeping full write access, and the pre-existing git rule
surviving. Then a LIVE canary through a real `cas_rs_plan` dispatch **against the current code**:
no-space redirect outside → DENIED, no-space append outside → DENIED, validator → ALLOWED, read →
ALLOWED, in-scope write → ALLOWED, verdict GATE-LIVE, corroborated by the `agent_audit` stream.

**TWO REASONS THE SUITE ALONE PROVES NOTHING — both measured here, not hypothetical.**
1. It assumes `agent_type` arrives as `"cas_rs_plan"`. If that were wrong every DENY would be
   theatre while the real gate sat inert. Only a live canary settles it.
2. **It was 32/32 GREEN while two bypasses were live** (DL-216): every escape case used a SPACED
   redirect, and `shlex` does not split `>path`, so the attached form was never exercised. A suite
   that only tests the shape the implementation already handles measures the implementation against
   itself. **A canary must be re-run after ANY change to the gate** — the first one certified code
   that no longer exists.

**Residuals — state these, do not round up to "confined".**
1. **Fail-open by OMISSION.** Only the six listed `agent_type`s are confined. A new planner or QA
   persona is unconfined until its name is added to `WRITE_CONFINED_AGENTS`.
2. **Not OS-enforced.** It parses shell text. Real filesystem confinement needs the settings
   sandbox (`denyWrite`), per HYLLA.md §1's isolation bullet.
3. Builders are intentionally NOT confined — they must write production code.

## Checking

```
python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/<cascade-id>
```

Checks: valid JSON · filename matches `id` (`cascade.json` is EXEMPT — its stem is `cascade`, its id
is the cascade root's) · no duplicate id · **unknown keys REJECTED** · required keys present
(`unknowns` empty-legal, key-absent FAIL) · droplets of `kind: build` or `probe` carry the planner
field set (a `research`/`audit` droplet is NOT checked for it) · every `seams[]` entry carries all
three of `producer_ref`/`consumer_ref`/`wire_ref` ·
QA nodes carry `target_id` + a valid `qa_phase` · **every `kind: plan` node has BOTH plan-QA twins,
correctly targeted, correctly KINDED, and carrying NO `blocked_by`** (DL-236 — the seal blocks on
every plan-QA twin, so a twin blocking on its own target makes the seal's pair a 2-cycle) ·
**no `kind: plan` or `kind: build` node is `complete` without BOTH build-QA twins, each `blocked_by`
its target and each carrying a recorded `outcome.verdict`** (DL-213) · **exactly ONE `kind: seal`
node per cascade**, `structural_type: "confluence"`, `blocked_by` every plan-QA twin, with every
`kind: build` droplet transitively `blocked_by` it · `anchor_state` present and valid on every
context block · every `blocked_by` resolves · **acyclic**, by Kahn.

**That list is the SHAPE of what is checked, not an inventory.** `check_nodes.py` is the authority
and has grown well past it — file-overlap without a blocker, crate reachability against
`Cargo.toml`, split verdicts, unstarted blockers under a complete node, seal coverage, and prose
`file:line` bounds are all hard FAILs and none is named above. Read the FAIL message; it names its
own rule and cites the section it enforces.

**`check_nodes.py` reads ONE DIRECTORY by construction** — its record intake is `d.glob("*.json")`
over the cascade directory it is given, non-recursive, so the rest of `docs/cascades/` is invisible
to it. **No acceptance clause may quantify over the whole tree through this instrument**: a clause
reading "no node anywhere" or "every record under `docs/cascades/`" is satisfied by one directory
and passes by sampling. A tree-wide property needs a tree-wide instrument, named explicitly.

**ADVISORIES are reported and NEVER gate.** The checker prints `advisories=N` beside `problems=N`.
They flag judgements a checker cannot decide — a `validation_plan` naming no falsifier, a
duty-shaped acceptance clause, an unstruck `OWED NON-WRITABLE FIELD EDIT` comment. `advisories=0` is
not required for GREEN, and a non-zero count is not licence to ignore them: a QA lens reads every one
and says which it accepted.

**Why build-QA is checked at `complete` and plan-QA at existence.** Plan-QA gates DESCENT, so a plan
without it may not spawn children at all — it must exist immediately. Build-QA happens later in the
node's life, so requiring it up front would red every cascade the moment it is planned. Tying it to
`complete` is what makes **`complete` unclaimable without QA**. Negative-tested: flipping one build
droplet and the plan root to `complete` with no QA nodes added yields four FAILs and RED.

**Exempt from build-QA by construction:** `qa-*`, `probe`, `audit`, `human-verify`, `research`.
Those kinds ARE verification or evidence dispatches; requiring twins on them recurses without bottom.

**The checker has its own negative tests** — `.claude/skills/cascade/check_nodes_test.py`, 16 cases,
each mutating a real cascade and asserting the verdict FLIPS. **A rule with no test that makes it go
RED is not a rule**: this validator's first green run certified a cascade with zero QA nodes, and on
the same day `subagent_gate_test.py` was 32/32 green while two real bypasses were live. Run it after
any change to `check_nodes.py`.

**Not a CI gate, deliberately.** Coupling the product merge gate to dev-tooling format is a
dependency we do not want. The orchestrator runs it at plan-close; plan-QA-falsification re-runs it.

**FIRST RUN, and the lesson — do not repeat the mistake it records.** `docs/cascades/00-2026-08-09-pdfcaps`,
planner-written cold, returned **GREEN at 11 nodes**, and that GREEN was WRONG: the checker computed
`qa_nodes` and only PRINTED it, so it certified a cascade with ZERO QA nodes — mechanically blessing
the absence of the review §5.3 mandates. Two independent QA lanes caught it. With the twin check
added it goes RED on that same input, and GREEN at 13 once the QA nodes exist.
**A checker that reports a number without asserting on it is not a check.**

## Quoting a BAD ref inside a record

Every `<path>:<line>` in `objective`, `acceptance` and `context_blocks[].ref` is validated: the path
must resolve inside the repository and the line must be in range. `unknowns` is checked for presence
and list type and by no ref rule, so a ref written there is unvalidated. Prose carries no escaping
convention, so **a ref quoted as an EXAMPLE is indistinguishable from a ref cited as an anchor**,
and backticks do not exempt it — the pattern's left boundary matches after one.

So a record describing a broken ref reports itself. Write the example without a `:N` suffix:

    NOT:  cites `../GROUNDING_MOMENTS.md:5`, which escapes the repo
    USE:  cites `../GROUNDING_MOMENTS.md` at line 5, which escapes the repo

`comments[]` is EXEMPT and is where a full literal belongs — it is the append-only audit trail and
is never rewritten to satisfy a checker.

**Why the rule is not an exemption instead.** A carve-out for backticked refs would let any bad
anchor hide behind backticks, which is the same shape as the bypasses inventoried in
`docs/DEFERRED.md` AF38. The convention costs one word; the exemption costs the rule.

## `anchor_text` — proving an anchor points at what it claims

A `context_blocks[].ref` can RESOLVE and be IN RANGE while pointing at code it does not describe.
The checker cannot see that on its own: it verifies existence and bounds, never MEANING. Line numbers
drift under any edit above them, and a label reading "RE-DERIVE" does not stop it — records carrying
exactly that label have drifted anyway.

Add an OPTIONAL `anchor_text` and the checker asserts the cited line, or anywhere in the cited RANGE,
contains it:

    {
      "kind": "code",
      "ref": ".claude/skills/cascade/check_nodes.py:1025",
      "anchor_state": "existing",
      "anchor_text": "CB_REF = re.compile",
      "label": "the structured-ref pattern"
    }

Omit it and the existence+bounds bar is unchanged and nothing FAILS — but on a record that can still
dispatch, a line-numbered `existing` ref without the field is reported as an **ADVISORY**, because
nothing then checks the lines still say what the record read. A whole-file ref and `anchor_state:
"new"` are exempt: neither has bytes to compare, and both are already REJECTED for carrying the
field. A `complete` or `failed` record is exempt too — it dispatches nobody, so its refs are
historical record rather than a hazard.

**Choose an anchor the language pins.** A module docstring must be the first statement, so
`file.py:1-2` with the docstring's opening words cannot drift the way a hand-picked line can. Prefer a
declaration (`def name`, `CONST = `) over a line of body, and a short distinctive substring over a
whole line — the assertion is `in`, not equality, so trailing edits do not break it.

**What the checker REJECTS.**
A `ref` with NO line number takes the whole-file branch, which has no cited line to assert against, so
an `anchor_text` there is REJECTED — the checker names the id, the ref and the field rather than
skipping the block. Same for a value that is present but empty or not a string.
`anchor_state: "new"` carrying an `anchor_text` is REJECTED: a not-yet-written symbol has no bytes to
match, so the pair is contradictory rather than merely unused.
A `ref` that is absent or only whitespace is REJECTED on the `ref` itself — with no location to
resolve, every anchor check would skip the block silently and the author would read that GREEN as
their anchor being enforced.
The value is matched literally against the file's own bytes, so it is subject to the same quoting rule
as any other example: keep a `<path>:<line>` out of it, or the checker validates your example as a
reference.

## Prose citations — the name you write beside a line number

`objective` and `acceptance` have no `anchor_text` field to compare against, so a citation there is
checked for existence and bounds and nothing else. Measured against real bytes across two cascades,
roughly 85% of prose citations no longer point at what they claim, and most of those sit in prose.

So the checker reads the name you write NEXT TO the citation, and it reads it only if that name
LOOKS like code: carrying `_` or `::` or `()`, or spelled in interior camel case — at least one capital
past the first CHARACTER, every such capital opening a run of at least one lower-case letter or digit,
and at least one capital run, the first included, reaching a lower-case letter. A word whose only
capital is its head, `Default`, has no such capital and stays English. Write `emit_report at x.rs:12`,
or `x.rs:12
IngestOutput`, or put such a name in backticks, and on a record that can still dispatch the checker
asserts lines 12 of `x.rs` contain it — reporting an **ADVISORY**, never a FAIL, when they do not.
A range is a reading window: `x.rs:12-40` is satisfied by the name appearing anywhere inside it.
A QUALIFIED name is matched on its tail as well, because a record writes `Type::method()` where the
file declares the method bare, and a literal compare there accuses a correct citation.

**It can accuse a citation that is BYTE-CORRECT, which is why it only ever advises.** The shape test
is all that separates a name from a word, so an English word written in a code shape still binds —
a snake_case word, a `()` suffix, or a proper noun spelled like a type such as `RunDir`. When the
advisory quotes lines that plainly contain what you meant, the advisory is the thing that is wrong:
say so in the record rather than re-deriving a line that was already right.

**What it CANNOT catch, and the silence is not a certificate.** A citation with no name beside it
(`x.rs:12 bounds-checks every ref`) carries no claim to compare and is never advised. Neither is a
name in the SENTENCE next door, a name spelled in ordinary words, a run holding whitespace, `/` or a
lone `:` — those are phrases and paths, never names — or a claim about what the lines MEAN rather
than which bytes they hold. The four shape tests above are ALTERNATIVES and any one of them binds,
so `HTTP::GET`, `AF7_MAX` and `AF7()` are names here whatever their capitals do. Two shapes carrying
none of `_`, `::` or `()` fall outside the camel test and stay silent: a token whose every capital run
is capitals-and-digits — `AF7`, `E4C0`, `MV3`, `FE3B`, `HTTP2`, `G12`, and `fpsP95`, whose lower-case
head run is no capital run at all — and a token carrying two ADJACENT capitals PAST ITS HEAD, which
`crates/` and `app/src` are full of: `ToolUIPart`, `NotAGitRepo`, `encodeURIComponent`, `WebGL2`. A
LEADING pair is not adjacency here, because the head run is allowed to be empty and the second capital
of the pair opens a run of its own: `BTreeMap` and `IPv4` are names. `NonZeroU32` and `AtomicU64` are
names too — one capital run reaching a lower-case letter is enough, the first included.

**Not double-reported.** A citation that does not resolve, or that points past EOF, is the existence
rule's finding and this one stays quiet — one cause, one line. That is also why a synthetic fixture
literal quoted as INPUT is safe here: a path that does not exist is a missing path, never a drifted
anchor. `unknowns`, `validation_plan` and `comments[]` are out of scope; the last is the append-only
trail, where a withdrawn claim is supposed to stay as it was written. A `complete` or `failed`
record is out of scope too, for the reason the `anchor_text` advisory gives.
