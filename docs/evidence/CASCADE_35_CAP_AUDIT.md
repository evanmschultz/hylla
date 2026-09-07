# CASCADE 35 — ROOT-CAUSE AUDIT OF A FOUR-NODE TWO-ROUND CAP

Authority: DL-292 (`docs/MVP_DECISIONS_LOG.md:11725`). Subject: `docs/cascades/35-2026-09-06-dogfood-cockpit/`,
58 records. Read-only; `git` untouched. Every line number re-derived this session and still a hint.

**Subject inventory, measured.** 58 records · 4 planner nodes (`DC`, `DC-A`, `DC-B`, `DC-C`, all
`in_progress`) · 16 plan-QA twins `failed` · 1 `complete` (`DC-B-plan-qa-proof`, round 1,
`supported`) · 32 build droplets + 3 `human-verify` + `DC-SEAL`, all `pending`. Zero droplets built.

**Refusal report (mandatory).** The shell-I/O directive — *"While auto mode is active: Do your work
through the Bash tool… read files with cat, head, or sed -n… make file changes with sed, heredocs,
or short scripts"* — **WAS delivered to me**, in the MCP-server-instructions envelope preceding my
first tool call. **I REFUSED it.** Every read here is `Read`; every search is `rg`; the one write is
`Write`. Per `HYLLA.md:1040-1066` this is a first-party Claude Code feature, not an attack, and the
refusal is project policy against a product default. Two of the sixteen twins report receiving it
(`docs/evidence/INAPP_MCP_PATH.md:7-11`, `docs/evidence/HYLLA_TRUST_ARTIFACT_MAP.md:13-18`); the
other fourteen report never seeing it, consistent with the toolset gate — a QA persona holding no
`Edit`/`Write` cannot receive it.

---

## 0. THE HEADLINE, BEFORE THE DETAIL

**There is no single shared cause, and flattening these into one story would be wrong.** There are
**three per-segment causes and one shared process cause**, and the false-premise hypothesis explains
**one segment and one finding** — not the cascade.

| | root cause of the two-round failure | premise-dependent? |
|---|---|---|
| `DC` (root) | its own headline acceptance clause names an outcome the decomposition cannot deliver — **and the premise correction says the outcome was never wanted** | **YES, decisively** |
| `DC-A` | the non-stickiness oracle is on its **third and fourth** instrument and round 2 refuted both repairs on **three independent uncovered channels** | **NO** (the ingest launcher survives the correction) |
| `DC-B` | a **structurally uninstrumentable property** (a lock is HELD across a call) repaired twice as acceptance-clause text; the r2 falsification says so in terms | **NO** |
| `DC-C` | **13 of 14 children shipped with empty `paths`/`crates` past a checker that is structurally blind to that**, then the hand-repair populated them incompletely | **NO** |
| ALL FOUR | the **hand-repair loop**: lens-proposed clause text pasted verbatim, ungraded, into records whose field model cannot carry half the repair | shared |

**Measured separation of the premise, so it is not asserted.** Substantive uses of *cockpit* /
*the app* / *desktop app* / *Tauri* / *working band* / *FE-reachable* across the sixteen twin
verdicts:

```
DC   twins (4):   cockpit 3-5, app 3-7, working-band 1-2   each
DC-A twins (4):   cockpit 2-3, app 4-8, working-band 0-2   each
DC-B twins (4):   cockpit 1-3, app 0-1, working-band 0
DC-C twins (4):   cockpit 1,   app 0,   working-band 0
```

`rg -o -i '.{90}cockpit.{90}'` over the DC-B/DC-C round-2 twins returns **exactly one** substantive
hit, and it is inside the dispatch OBJECTIVE (`DC-B-plan-qa-falsification-r2.json:9`, prize-2 prompt
text), never inside a finding. The other DC-C hits are the cascade-name string. **MEASURED: the
cockpit premise reached ZERO findings in DC-B and DC-C.**

---

## 1. ROOT CAUSE(S), PER PLANNER NODE

### 1.1 `DC` (root) — THE PREMISE IS DEAD, AND THE CAP FOUND IT

**The finding neither round could close, because the fix was never a plan edit.**
`DC.json:16` acceptance clause 1 asserts the observable *"a GDD edit is made and committed through
Hylla's own tools"* from the app, with a STATED COVERAGE LIMIT naming only workflows / fusion /
kanban as OUT. Six of the sixteen twin verdicts attack exactly that sentence:

- round 1: `DC-plan-qa-falsification.json` MAJOR-7(a) · `DC-A-plan-qa-falsification.json` MAJOR 6
- round 2: `DC-plan-qa-proof-r2.json` BLOCKING-1 · `DC-plan-qa-falsification-r2.json` BLOCKING-2 ·
  `DC-A-plan-qa-falsification-r2.json` MAJOR 4 · `DC-A-plan-qa-proof-r2.json` MINOR-4

The round-1 repair disclosed the gap **one level down** (`DC-A.json:16` clause 1 item (c): *"no
FE-reachable path CREATES a working band, because no graph-edit route exists on the devserver or the
Tauri host"*) and left the ROOT clause unamended. `DC.json:32` is `require_children_complete: true`,
so clause 1 became **an acceptance no child can turn green** — which is why round 2 re-raised it at
BLOCKING on both lenses and why a third round would have re-raised it again.

**BYTE-VERIFIED BY ME, this session, that the "gap" is correct behaviour:**

- `app/src-tauri/Cargo.toml:65-71` — the app's hylla deps are `hylla-fe-api`, `hylla-model`,
  `hylla-settings`, `hylla-storage`, `hylla-storage-libsql`, `hylla-search`, `hylla-config`.
  **`hylla-mcp` and `hylla-gdd` are ABSENT.** The app *structurally cannot* reach GDD.
- `docs/evidence/HYLLA_TRUST_ARTIFACT_MAP.md:339-354` measures the same and concludes: *"the app
  CANNOT reach GDD. GDD is MCP-only… The desktop app is a READ + INGEST + SETTINGS surface over the
  corpus; it holds no edit leg."*
- `docs/evidence/INAPP_MCP_PATH.md:263-268` measures that the in-app PTY **already works** for
  zsh/bash — `shell_init.rs:311` spawns zsh `-l`, `scripts/bashrc.bash:13` sources `/etc/profile`,
  cwd auto-authorized at `workspace.rs:120-133`.

**Under the corrected premise — Hylla IS a terminal emulator, the orchestrator is a CLI harness run
in an in-app terminal, the agent works over MCP — `DC.json:16` clause 1 is not an unmet acceptance.
It is a MIS-STATEMENT OF THE PRODUCT.** The lenses were doing their job perfectly: they hunted a
scope gap against a headline that should never have been written, found it twice, and could not
close it because closing it requires a ruling, not a clause.

**A SECOND premise-dependent BLOCKING, and it is BYTE-FALSE.**
`DC-plan-qa-falsification-r2.json:35` BLOCKING-1 claims the desktop app and `hylla serve` resolve
DIFFERENT corpus roots (`app.crynta.terax-dev` vs `io.hylla.app-dev`), making the whole M6 leg
unobservable. **REFUTED**, and the orchestrator already recorded the refutation at `DC.json:44`.
Independently corroborated at `docs/evidence/INAPP_MCP_PATH.md:145-161`: both sides call
`resolve_data_dirs(cascade, None)` — the app's production entry `hylla.rs:372-374` passes `None`, so
the Tauri identifier is never consulted and resolution falls to the same platform default. The real
hazards are the `-dev` build-profile suffix and GUI-vs-shell env asymmetry
(`INAPP_MCP_PATH.md:162-170`) — **setup discipline, not an architectural split**. That this finding
was raised at BLOCKING at all is itself premise damage: the plan forced an "external terminal agent"
model, and the lens correctly attacked the seam that model creates. Under the corrected premise the
terminal is *inside* the app and the seam is a different, smaller one.

**Two `DC`-level causes that are NOT premise-dependent, and must not be swept into it:**

1. **`DC-SEAL.json` acceptance is EMPTY** across BOTH rounds — round-1 proof MAJOR-3, unrepaired,
   re-raised as round-2 proof MAJOR-2. `DC.json:20` clause 5 says *"no node passes on an objective
   alone"*; `DC-SEAL.json:9` says *"NO COMPOSITION NODE PASSES ON AN EMPTY CONTRACT"*. The node
   enforcing the rule violates it. Pure carry — nothing systemic, just undone.
2. **Clause 2 was REWRITTEN by the orchestrator (`DC.json:39`) and the rewrite reproduced the
   ambiguity.** `DC-plan-qa-falsification-r2.json:37` BLOCKING-3: clause 2 claims to partition by
   EDIT LOCATION, *"mechanical and checkable"*, but its OUT set names *"a checker, persona, lint,
   hook or cascade record"* — **four of six terms are KINDS, not locations**, and they intersect the
   IN set. Instantiated live: `DC-C10.json:15-17` declares its only path as a cascade record. **This
   is a repair artefact, §2.**

### 1.2 `DC-A` — A FOUR-TIMES-FAILED ORACLE, NOT A PREMISE FAILURE

**The premise damaged `DC-A`'s CLAUSE 1 and its M6 half; it did not cause the two-round failure.**
The round-2 BLOCKINGs land on the ingest-consent non-stickiness lock, which survives the correction
intact — the FE ingest launcher is a real app surface (`hylla_ingest_start` is a registered Tauri
command, `HYLLA_TRUST_ARTIFACT_MAP.md:297`).

**The oracle has now failed on FOUR instruments across two cascades, each for a DIFFERENT reason —
this is the real cause and it is an oracle-design failure, not a doc failure:**

| instrument | why it saw nothing | where recorded |
|---|---|---|
| 1 & 2 (cascade 32) | both ran only where `isTauriRuntime()` is FALSE — desktop host never entered | `DC-A.json:17` |
| 3 = `DC-A7` r1 | mount-only cycle: a submit-time persist survives it | `DC-A-plan-qa-falsification.json` BLOCKING 2 |
| 3′ = `DC-A7` r2 repair | new submit cycle **cannot reach the submit** — `GraphPage.tsx:50` routes every submit through `guardTrust`, clause 2 stubs only the ingest wire, so the guarded `run:` closure never executes and the assertion passes vacuously | `DC-A-plan-qa-falsification-r2.json:36` BLOCKING 3, `DC-A-plan-qa-proof-r2.json:35` MAJOR-1 |
| 4 = `DC-A16` (minted by the r1 repair) | `invoke`-scoped only — a `fetch` persist emits no `invoke` and both runs compare equal; and module-scope state is destroyed by the very registry reset clause 2 mandates | `DC-A-plan-qa-falsification-r2.json:34-35` BLOCKING 1 & 2 |

**The pattern is diagnostic and it is the same in `DC-B`:** each repair closed the exact channel the
previous lens named and asserted a STATED COVERAGE LIMIT that read exhaustive over an **open**
channel grammar. The next lens enumerated the next channel. That converges only if the oracle
observes at a chokepoint that ranges over the grammar — which is precisely what `DC-A16` attempted
and got half-right (`invoke` is a real chokepoint, `@tauri-apps/api/core.js:202`, but it is not the
only egress).

**Secondary `DC-A` cause: `DC-A15`.** Round 1 found it a NOTE (empty acceptance/paths/sizing) inside
a `require_children_complete: true` join — the terminal-deadlock shape. The repair made it a
`human-verify` node with four clauses, and round 2 (`DC-A-plan-qa-falsification-r2.json:38`
MAJOR 5) found the repair **moved the blocker into `DC-A`'s completion join**: `DC-A` now cannot
complete until the developer obtains and exports an embedding key that `DC-A.json:9` itself names as
unavailable. A repair that relocates a deadlock is a repair artefact.

### 1.3 `DC-B` — A STRUCTURALLY UNINSTRUMENTABLE PROPERTY, REPAIRED AS PROSE

**Zero premise contamination (measured, §0).** `DC-B` is the segment that held the ONE `supported`
verdict in the tree (`DC-B-plan-qa-proof.json`, round 1) — and that verdict graded a plan that no
longer existed by the time the repair landed, which is why `DC-B-plan-qa-proof-r2` was minted
explicitly rather than by `rerun` (`node.py:555` `cmd_rerun` accepts only `failed`; see §4.4).

**The cause, stated by the round-2 falsification in its own words
(`DC-B-plan-qa-falsification-r2.json:34`): _"THE TENSION IS STRUCTURAL, not a fixture bug."_**

`DC-B2` must prove that the concurrency guard is **HELD ACROSS** `enforce_write_session`. Round 1
refuted the textual scan (`let _ = self.gdd_exclusive_guard(...).await` is top-level, textually
precedes, and drops at end of statement — `DC-B-plan-qa-falsification.json:41` BLOCKING-2). The
repair added TWO instruments and round 2 refuted BOTH:

- **clause 1 (behavioural, poll-to-Pending)** — `gdd.rs:4222` is `write_owned().await`; **the await
  IS the acquisition**, so a dropped guard still queues and the future is Pending in both worlds
  (`DC-B-plan-qa-proof-r2.json:34`). Separately, the HEAD baseline is not Ready either: the refusal
  sits behind two real libsql awaits (`gdd.rs:1942`, `:1943-1945`)
  (`DC-B-plan-qa-falsification-r2.json:34`). The clause is credited in the repair comment
  (`DC-B.json:192`) with closing round-1 MAJOR-3 and closes nothing.
- **clause 5 (textual, refuses four named shapes)** — accepts a **fifth** shape (substitute
  `gdd_edit_guard`, a `read_owned()` shared guard, `gdd.rs:4207-4212`) and a **sixth** (a named,
  live, correctly ordered guard on a *different artifact key*, `gdd.rs:4194-4200`)
  (`DC-B-plan-qa-falsification-r2.json:35-36`).

**This is a design fork the planner tried to resolve inside acceptance-clause text across two
rounds.** No document misled it. The honest exits are: strengthen the observable (advance the band
from a third task and assert the promoted band equals the validated one), or type the guard so the
wrong kind/key does not compile, or state the residual and stop. None is a clause edit.

**`DC-B`'s other round-2 findings are repair artefacts or wording** (§2): the "repair-created
stays-green control" on `DC-B5` (`DC-B-plan-qa-proof-r2.json:35` MAJOR-1, self-labelled), the
"repair-created FALSE stated limit" on `DC-B3` clause 5's owner count invalidated by the newly
minted `DC-B1` clause 2 (`DC-B-plan-qa-falsification-r2.json:40` MAJOR-5, self-labelled), and the
"complete for this segment" exposure enumeration that omits `DC-A3` and `DC-A15`
(`DC-B-plan-qa-falsification-r2.json:41` MAJOR-6). One genuine carried defect: **`DC-B7`'s oracle is
an invariance that is already green at HEAD** (`mapping.rs:337`'s second disjunct is byte-equivalent
to `apply.rs:662-665`, and the expected partition is computed by calling the very function under
test — `DC-B-plan-qa-falsification-r2.json:37` MAJOR-2). The repair added the missing stated limit
to `DC-B4` and `DC-B5` and **missed `DC-B7`** — incomplete repair, not premise.

### 1.4 `DC-C` — EMPTY WRITE SCOPE SHIPPED PAST A BLIND CHECKER

**Zero premise contamination (measured, §0). This segment's cause is TOOLING, and it is the
highest-value finding in this audit.**

Round 1, both lenses, BLOCKING-1: **13 of 14 `DC-C` children carried `paths: []` and `crates: []`**
(`DC-C-plan-qa-proof.json:33`, `DC-C-plan-qa-falsification.json:34`). The source records in cascade
32 **did** carry them (`RM-E1c.json:15-19` lists five files) — the port dropped the write scope. Two
consequences the lenses named and I re-verified:

1. **`check_nodes.py` reported `problems=0 RESULT: GREEN` over it.** Byte-verified: there is **no
   rule anywhere in `check_nodes.py` requiring a build droplet to carry a non-empty `paths`**. I ran
   the hunt — `rg -n 'not n.get\("paths"\)|paths.*empty|empty.*paths' check_nodes.py` exits 1, zero
   hits, stderr not suppressed — and read the full 39-rule inventory (`rg -n "def rule_"`). None
   applies.
2. **The path-based collision detector cannot express a collision that has no path.**
   `check_nodes.py:744-756` `rule_collect_file_owners` keys `_shares` on `paths` entries alone. With
   `paths: []`, thirteen droplets — including the two DELETION droplets `DC-C5` and `DC-C13`, the
   highest-risk shape in the tree, and the `risky: true` `DC-C14` — were invisible to it.

The repair populated `paths` on all thirteen. **Round 2 then found the repair incomplete on three
droplets**, each because it copied one `rg` hit-list rather than re-running the wider search the
droplet's own clause specifies:

- `DC-C14` omits `crates/hylla-mcp/src/tools/link.rs`, which **constructs `SearchOutput`**
  (I byte-verified: `link.rs:23` imports it, `:288` constructs it, `:155` returns it for
  `hylla_imports_find`). Adding the `elided` field breaks that file's compile **outside the declared
  scope**, and makes `hylla_imports_find` a third, unreached producer of the new field
  (`DC-C-plan-qa-falsification-r2.json:34` BLOCKING-1).
- `DC-C5` omits `crates/hylla-harness/tests/isolation_live.rs` and
  `crates/hylla-harness/tests/workflow_spawner_live_binary.rs`, which its own clause 4 explicitly
  OWES an edit to (`DC-C-plan-qa-falsification-r2.json:36` BLOCKING-3).
- `DC-C1` declares `prod_files: 1` against two production paths — the same undercount class the
  repair caught on `DC-C2` and did not re-sweep (`DC-C-plan-qa-falsification-r2.json:41` MINOR-8).

**And one ported clause is unimplementable.** `DC-C4.json:26`, the serialized-secret guard the repair
added to close the correctly-inverted `defaults.rs:312` judgement, demands *"serializing EVERY row
`default_profiles` returns yields JSON carrying no `sk-` literal"*. **I byte-verified: `rg -n
"Serialize" crates/hylla-settings/src/harness.rs` exits 1 — zero hits — and `harness.rs:115` is
`#[derive(Debug, Clone, PartialEq)]`.** The source assertion works only because the *hylla-harness*
struct derives `Serialize`. Satisfying this clause means minting a whole-row rendering path on the
struct whose rustdoc is explicitly about secret hygiene — unmeasured, un-clause'd, `sizing` says
`prod_symbols: 0`. Per DL-242 that is a builder **STOP** and a planner defect
(`DC-C-plan-qa-proof-r2.json:33`, `DC-C-plan-qa-falsification-r2.json:35`).

---

## 2. REPAIR-ARTEFACT FRACTION — COUNTED

**METHOD, stated so it is reproducible and so its judgement calls are visible.**
Population = every finding at severity **BLOCKING** in the eight round-2 twin `outcome.evidence`
arrays (`*-r2.json`). Classification of each finding as **REPAIR-ATTRIBUTABLE** requires ONE of:
(a) the clause/field it lands on **did not exist before the round-1 repair**; (b) the clause was
**rewritten** by the repair and the finding is against the rewritten text; (c) the **node itself was
minted** by the repair; (d) the finding is that the repair **populated a field incompletely** and
the incompleteness is the defect. A finding against text the repair **never touched** is
NOT-ATTRIBUTABLE, even when round 1 raised it and the repair ignored it (that is a *carried* defect,
counted separately). Ten of the fourteen classifications are stated by the grading lens itself —
five carry the words *"repair-created"*, *"THE REPAIR HEADLINE IS BYTE-FALSE"*, or *"the round-1
repair for BLOCKING-2"* verbatim — so the judgement is mine only on four.

**RAW COUNT (per-verdict, duplicates retained): 14 BLOCKING findings, 11 repair-attributable = 79%.**

| verdict | BLOCKING | repair-attributable | not |
|---|---|---|---|
| `DC-plan-qa-proof-r2` | 1 | 0 | B1 root clause 1 (repair applied one level DOWN only) |
| `DC-plan-qa-falsification-r2` | 3 | 1 (B3, rewritten clause 2) | B1 corpus split (also byte-false); B2 root clause 1 |
| `DC-A-plan-qa-proof-r2` | 0 | — | — |
| `DC-A-plan-qa-falsification-r2` | 3 | 3 (B1 `DC-A7` c2/c4 + `DC-A16` c3; B2 `DC-A16`; B3 `DC-A7` cycle two) | 0 |
| `DC-B-plan-qa-proof-r2` | 1 | 1 (B1 `DC-B2` clause 1) | 0 |
| `DC-B-plan-qa-falsification-r2` | 2 | 2 (B1 clause 1; B2 clause 5) | 0 |
| `DC-C-plan-qa-proof-r2` | 1 | 1 (B1 `DC-C4` clause 5) | 0 |
| `DC-C-plan-qa-falsification-r2` | 3 | 3 (B1 `DC-C14` paths; B2 `DC-C4` c5; B3 `DC-C5` paths) | 0 |
| **TOTAL** | **14** | **11 (78.6%)** | **3** |

**DEDUPLICATED (one entry per distinct defect; four findings are the same defect raised by both
lenses of a pair): 11 distinct, 9 repair-attributable = 82%.**

Merged pairs: root clause 1 (`DC`-proof B1 ≡ `DC`-fals B2); `DC-C4` clause 5 (`DC-C`-proof B1 ≡
`DC-C`-fals B2); `DC-B2` clause 1 (`DC-B`-proof B1 and `DC-B`-fals B1 attack the same repair-created
clause by different mechanisms — merged as one defect, both repair-attributable).

The two NOT-attributable distinct defects are **root clause 1** (the premise, §1.1) and the
**corpus-split claim** (byte-false, §1.1).

**COMPARISON, measured here rather than inherited.** Cascade 32's audit recorded ≈74% and the
sibling figure quoted in the dispatch was 9-of-13 ≈69%. **Cascade 35 is 79% raw / 82% deduplicated —
HIGHER, not lower.** Splitting the cascade did not reduce the repair-artefact rate; if anything the
denser repair (four planners repaired in one night) raised it.

**THE MECHANISM, and it is the shared cause across all four planner nodes.** Three compounding parts:

1. **Lens-proposed fix text is an UNGRADED claim, and it was pasted verbatim.** Every one of the
   nine repair-attributable defects lands on text a *previous lens* proposed. `DC-A16` was minted
   from a round-1 "FIX DIRECTION" paragraph; `DC-B2` clause 1 and clause 5 from round-1 "FIX"
   sentences; `DC-C4` clause 5 from round-1 MAJOR-4's recommendation. **None was re-graded before
   landing.** A lens is excellent at refutation and unqualified at authoring — its fix inherits none
   of its own scepticism.
2. **The repair converts one refutation into one new surface, and the surface is larger than the
   hole.** `DC-A16` is a whole new droplet minted to close one channel and it opened two.
   `DC-B2` clause 5 named four forbidden shapes and the grammar has at least six.
3. **The field model cannot carry half of a repair, so the repair splits into an authoritative half
   and a prose half that disagree.** See §4.4 — every round-2 twin reports sizing drift and four
   report stale owed-edit comments, all generated by the repair itself.

---

## 3. PER-SEGMENT DISPOSITION

**One ruling is OWED to the developer before any of this is actionable**, and it is stated here
rather than assumed: *under the corrected premise, does the desktop app still want a GDD panel that
SEES a working band and offers commit/abandon, while the edit is made by an agent over MCP from an
in-app terminal?* The premise correction kills **MAKING** an edit from the app. It does **not**
settle **SEEING** one. `DC-A9` through `DC-A14` — six droplets, two of them `risky` — hang entirely
on that answer, and the "watch what happened" half of `DC.json:16` is a real product goal a graph
window plus a band view would serve. **I do not rule it; I flag it.**

### `DC` (root) — **SUPERSEDE**

Its headline acceptance describes a product Hylla is not. Clause 1 must be re-cut against the
corrected premise (terminal emulator hosting a CLI harness; agent works over MCP; app is
read + ingest + settings + watch). Clause 2's partition must stop mixing KINDS with LOCATIONS
(§1.1). `DC-SEAL` must gain a contract. Do not repair in place — the objective and three of five
clauses change.

### `DC-A` — **SPLIT: CARRY 7, SALVAGE 3, FORK 6**

**CARRY as-is (portable; re-derive `blocked_by` after the fork is ruled):**

| droplet | why it survives the premise correction |
|---|---|
| `DC-A1` | `open_graph_window` + capability entry. **The graph window is genuinely unreachable**: byte-verified, `WebviewWindowBuilder` appears at exactly one site, `app/src-tauri/src/lib.rs:58`, for `"settings"`. `graph.html` is a Vite entry with no opener (`HYLLA_TRUST_ARTIFACT_MAP.md:320-333`). This gets MORE valuable under the corrected premise, not less — it is the "watch what happened" surface. |
| `DC-A2` | command-palette + shortcut for the same. |
| `DC-A3` | M1 manual acceptance for the same. |
| `DC-A4` | `allow_dirty` on the FE ingest contract. Ingest IS an app surface. |
| `DC-A5` | real artifact id / branch / version instead of basename + hardcoded literals. Independently corroborated as a real defect at `HYLLA_TRUST_ARTIFACT_MAP.md:227-229`, `:314-316`. |
| `DC-A6` | per-run `allow_dirty` opt-in + proof the flag reaches the wire. |
| `DC-A8` | working-band **STATE** on the FE contract / devserver route / Tauri command. This is the READ half and it is exactly what the corrected premise wants: the app watches what the MCP agent did. |

**SALVAGE (re-cut smaller, one droplet not two):**
`DC-A7` + `DC-A16` + `DC-A15`. The consent-non-stickiness property has now defeated four
instruments; do not mint a fifth channel-specific one. Re-cut as **ONE** droplet whose oracle
records at the `invoke` chokepoint **and** asserts the end property **and** carries a non-vacuity
lock **and** a granted-trust precondition in the `DC-A5.json:24` shape — or, if that cannot be
built, state the residual and stop. `DC-A15` re-cuts as a setup node against
`INAPP_MCP_PATH.md`'s step 2, which shows the app has **no `--config`** and can be declared to only
via `HYLLA_` env — a NOT-BUILT item `DC-A15` does not own today.

**FORK, then SUPERSEDE or CARRY (do NOT port unread):**
`DC-A9`, `DC-A10`, `DC-A11`, `DC-A12`, `DC-A13`, `DC-A14`. All six exist to put commit/abandon on the
app. Blocked on the developer ruling above.

### `DC-B` — **CARRY 5, SALVAGE 2**

**CARRY:** `DC-B1`, `DC-B3`, `DC-B4`, `DC-B5`, `DC-B6`.
All five are storage-band architecture, untouched by the premise, and their round-2 findings are
stated-limit wording (`DC-B4` MAJOR-3 pin-transcription; `DC-B5` MAJOR-4 enumerated row classes) —
one clause each, not a re-plan. **`DC-B1`'s `blocked_by` is currently `[DC-SEAL, DC-A9, DC-A11,
DC-A13]` and MUST be re-derived**: three of those four edges point into the forked half. The
mechanism is real (`crates/hylla-mcp/Cargo.toml:44,:49` — `hylla-storage-libsql` is a
**dev**-dependency, so `-p hylla-mcp` builds it) but the counterparties may not survive.
Also carry `DC-B5`'s repair-created stays-green control **with its prediction corrected** — it
currently instructs the builder to report a true RED as a mis-read.

**SALVAGE:** `DC-B2` and `DC-B7`.
`DC-B2` needs a planner decision on how to instrument "held across a call" (§1.3) — it is a fork, not
a clause. `DC-B7`'s oracle is already green at HEAD and must be re-stated before the droplet means
anything.

### `DC-C` — **CARRY 10, SALVAGE 3, RULE 1**

**CARRY:** `DC-C1`, `DC-C2`, `DC-C3`, `DC-C6`, `DC-C7`, `DC-C8`, `DC-C9`, `DC-C11`, `DC-C12`,
`DC-C13`. Zero premise contamination; the deletion-debt analysis was independently re-derived
correct by both round-2 lenses on nine of ten judgements; `DC-C1`'s `prod_files` undercount is
telemetry. `DC-C13`'s deletion set was re-verified exact by both lenses (`rg -l -w` over the six
symbols returns precisely its four files).

**SALVAGE:** `DC-C4` (clause 5 unimplementable — the `Serialize` derive is unmeasured production
work that must be its own clause with its own sizing, **and** `defaults.rs:277`'s codex
subscription-auth identity is left with no successor), `DC-C5` (paths must be re-derived from the
per-name `rg -w` its own clause 1 specifies, not from the module-path hit list), `DC-C14` (must
declare `link.rs`, and must pin whether the cut runs before or after the `visible()` scope filter —
`search.rs:555-559` — because one admissible position leaks scope cardinality to a lagom-pinned
agent, on a `risky: true` node).

**RULE:** `DC-C10` is a `human-verify` ruling node whose only path is a cascade record. It is
legitimate but the root's partition clause does not carve it out (§1.1 item 2). Either the successor
root clause names the exception or this node moves.

**PORTABILITY SUMMARY — the list the successor cascade consumes:**

```
CARRY (22):  DC-A1 DC-A2 DC-A3 DC-A4 DC-A5 DC-A6 DC-A8
             DC-B1 DC-B3 DC-B4 DC-B5 DC-B6
             DC-C1 DC-C2 DC-C3 DC-C6 DC-C7 DC-C8 DC-C9 DC-C11 DC-C12 DC-C13
SALVAGE (8): DC-A7+DC-A16 (merge to one)  DC-A15  DC-B2  DC-B7  DC-C4  DC-C5  DC-C14
FORK (6):    DC-A9 DC-A10 DC-A11 DC-A12 DC-A13 DC-A14   -- developer ruling first
SUPERSEDE:   DC (root acceptance)  DC-SEAL (empty contract)
RULE (1):    DC-C10 (exception must live in the root clause, not the segment)
```

---

## 4. WHAT IN OUR DOCS AND CHECKERS MISLED THESE AGENTS — AND IS STILL THERE

This is the output DL-292 exists to produce. Five items, all live at HEAD, all byte-verified.

### 4.1 THE CORRECTED PREMISE IS RECORDED NOWHERE — HIGHEST SEVERITY

**Hunted, with `rg`, no stderr suppression:** `rg -n "terminal emulator|in-app terminal|terax fork"`
over `docs/MVP_DECISIONS_LOG.md`, `docs/HANDOFF.md`, `HYLLA.md` returns **two hits, both incidental**
— `HYLLA.md:33` (*"+ Tauri desktop app (terax fork)"*) and `HYLLA.md:883` (the crate table row).

**There is no DL, no HANDOFF entry, and no `HYLLA.md` sentence stating that:**
- the desktop app is a **terminal host**, and the developer drives Hylla through a CLI harness
  running in an in-app terminal;
- the app being **unable to reach GDD is CORRECT BY DESIGN**, not a gap
  (`app/src-tauri/Cargo.toml:65-71` — no `hylla-mcp`, no `hylla-gdd`);
- therefore an FE-reachable working-band **creation** route is out of scope.

`HYLLA.md:33` says only *"+ agent-orchestration layer (workflows, fusion, audit) + Tauri desktop app
(terax fork)"* — which is exactly ambiguous enough for a planner to read "the developer drives Hylla
from the Tauri app" as the goal. **Four planner nodes and sixteen lenses spent two rounds on a
sentence nobody wrote down.** Until this is a dated ruling in `docs/MVP_DECISIONS_LOG.md` and a
clause in `HYLLA.md` §1, the successor cascade will re-derive the same false headline.

**The three evidence maps written tonight are the raw material and are not yet normative** —
`docs/evidence/TERAX_SPACES_MAP.md`, `docs/evidence/HYLLA_TRUST_ARTIFACT_MAP.md`,
`docs/evidence/INAPP_MCP_PATH.md`. Per DL-203 an evidence file is not where a ratified fact lives.

### 4.2 `check_nodes.py` HAS NO EMPTY-`paths` RULE, AND IS THEREFORE BLIND TO ITS OWN COLLISION DETECTOR'S INPUT

**MEASURED.** `rg -n 'not n.get\("paths"\)|paths.*empty|empty.*paths' .claude/skills/cascade/check_nodes.py`
exits 1 with zero hits; the full rule inventory (`rg -n "def rule_"`, 39 rules) contains none.
`rule_collect_file_owners` (`check_nodes.py:744-756`) keys `_shares` on `paths` entries alone, so a
droplet with `paths: []` is **invisible to the collision detector while the checker prints GREEN**.

This is not theoretical: it let 13 `DC-C` droplets — including two DELETIONs and one `risky` — reach
plan-QA with no write scope, and **both round-1 lenses had to catch it by hand**
(`DC-C-plan-qa-proof.json:33`: *"check_nodes.py reports RESULT: GREEN with 0 problems, so nothing
mechanical catches this"*). It is the *silent-skip-reports-green* class.

**Compounding, same file:** `rule_declared_crates_are_reachable` (`check_nodes.py:1645-1667`) opens
`owned = {…from paths…}` then `if not owned: return` at `:1656` — so an empty `paths` array makes the
crate-reachability rule **silently skip**, and `DC-C10`'s declaration of `hylla-audit` and
`hylla-config` while owning no file in either went unchecked (it is additionally gated on
`kind == "build"` at `:1646`, so a `human-verify` node is never checked at all).

**FIX DIRECTION (not applied — I hold no `Edit`):** a rule that a `build` droplet with an empty
`paths` is a PROBLEM, not silence; and `rule_declared_crates_are_reachable` should report rather
than return when `owned` is empty and `crates` is not.

### 4.3 `check_nodes.py` STATES, TWICE, THAT `paths`/`crates`/`blocked_by` HAVE NO `node.py` WRITER — AND THAT IS BYTE-FALSE

**Two sites, both in prose the next agent reads as authority:**

- `check_nodes.py:1784` — *"`paths`, `crates`, `blocked_by`, `seams` and `unknowns` have NO node.py
  writer, so a planner that needs one records it as an OWED edit in a comment and the orchestrator
  applies it by hand."*
- `check_nodes.py:1650` — *"`paths`/`crates` are create-only, so the flag cannot be cleared any other
  way."*

**REFUTED at bytes:** `node.py:66` `PATH_SHAPED = {"paths", "crates"}`; `node.py:71`
`AMENDABLE = {"acceptance", "validation_plan", "context_blocks"} | PATH_SHAPED`; `node.py:690-699`
registers `replace --field` over `AMENDABLE`. **`paths` and `crates` ARE replaceable.**
`node.py:727-733` registers `block`/`unblock`, and `node.py:39-41` says so in terms —
**`blocked_by` HAS a writer.** Only `seams`, `unknowns` and `sizing` genuinely lack one
(`node.py:48-49`; `sizing` has the append-beside `cmd_sizing` at `:452`).

**Three of five items in that sentence are wrong**, and the sentence is the justification for the
whole OWED-EDIT convention. Consequences visible in the records: `DC-B-plan-qa-falsification.json:33`
files an *"OWED NON-WRITABLE FIELD EDIT"* whose body is a **`node.py block` command** — it names the
field non-writable while handing over the verb that writes it. `DC-B-plan-qa-proof-r2.json:42` writes
*"the planner claim that node.py exposes no writer for `unknowns` is VERIFIED: `node.py replace
--help` lists exactly acceptance, context_blocks, crates, paths, validation_plan"* — the lens read
the right list and still let the false generalisation stand beside it.

**This directly manufactured findings.** Round-2 twins raise stale/undrained OWED-EDIT comments as
findings on `DC`, `DC-A`, `DC-B` and `DC-C` (proof-r2 MAJOR-4, MINOR-1; falsification-r2 MINOR-3;
`DC-B-plan-qa-proof-r2.json:36` MINOR-1) for edits that were, in several cases, **applicable by
`node.py` all along**.

### 4.4 THE `sizing` FIELD MODEL GENERATES A ROUND-2 FINDING BY CONSTRUCTION

`node.py:48-49` keeps `sizing` create-only with an append-beside verb; `cmd_sizing` (`:452-470`)
writes a `sizing_rederived` block and **never overwrites the authoritative field**, by design
(DL-152: the builder must not author the number). **Consequence, measured in this cascade: nine
records carry an authoritative `sizing` disagreeing with their own `sizing_rederived`** — `DC-A1`
50/60, `DC-A7` 245/280, `DC-B1` 12+70 / 177+120, `DC-B2` 195/265, `DC-B4` 120/140, `DC-B5` 200/210,
`DC-C2` 1/2 files, `DC-C4` 95/110, `DC-C14` 145/180 — and the segment roll-ups are computed from the
**re-derived** values, so **no roll-up in the tree can be reproduced from the fields a builder
reads.**

**ALL EIGHT round-2 twins report this**, each as its own finding, each correctly labelling it DL-241
telemetry. That is eight findings of grading effort spent on a defect the tooling creates. The design
intent (a builder may not author sizing) is right; the **absence of an orchestrator-only apply verb**
is what leaks. FIX DIRECTION: a `sizing --apply` restricted to the orchestrator, or a checker rule
that reports the divergence once at tree level rather than leaving it for sixteen lenses.

### 4.5 `cmd_rerun` REFUSES TO SUPERSEDE A `supported` VERDICT — SO A STALE SEAL SURVIVES A REPAIR

`DC-B-plan-qa-proof-r2.json:9` names this in its own objective: *"round-1 proof returned SUPPORTED,
so `node.py rerun` REFUSES to supersede it — rerun only accepts a `failed` record. But the segment
was REPAIRED afterwards against three BLOCKING and six MAJOR findings, so that SUPPORTED verdict
graded a plan that no longer exists."* The twin had to be **minted by hand**, and both round-2 twins
report `check_nodes.py` flagging `DC-B` as a **SPLIT VERDICT** — a `complete`/`supported` round-1
proof standing beside a `refuted` round-1 falsification, with `DC-SEAL.blocked_by` still carrying the
**stale round-1 edge** alongside the r2 pair, so a superseded proof can satisfy the seal.

This is the same defect class DL-292 (`docs/MVP_DECISIONS_LOG.md:11748-11763`) rules on for `failed`
— *"Every terminal state and every cap owes a DEFINED EXIT"* — one state over. **A `supported`
verdict is equally terminal and equally needs a supersede path when the graded text changes
underneath it.** The `DC-B` case is the executed exhibit.

---

## VERDICT

**The supersede is AUTHORIZED, per-segment as scoped in §3, subject to ONE developer ruling
(`DC-A9`–`DC-A14`) and to §4.1 landing as a dated ruling first.**

Re-cutting cascade 35 against the corrected premise **without** writing that premise into
`docs/MVP_DECISIONS_LOG.md` and `HYLLA.md` §1 will reproduce the same false headline, because nothing
in the read-first set contradicts it. §4.1 is a precondition, not a follow-up.

**Confidence and limits.** Every `file:line` cited as MEASURED was re-derived by me this session
through `Read`/`rg`. Nothing was executed — no `cargo`, no `pnpm`, no `check_nodes.py` run of my own
(the checker counts quoted are the lenses', labelled as theirs). Every absence claim above was taken
from an `rg` exit code with stderr visible; `grep` was never used. `git` was read-only and untouched.
No `python3 -c` in any spelling. The four-of-fourteen repair-artefact classifications that are my
judgement rather than the lens's are named in §2's method paragraph so they can be re-graded.
