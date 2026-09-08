VERDICT: the proposed repair is REFUTED. Do not build it.

**The error-code pin does not work on our toolchain.** `rust-toolchain.toml:2` = `channel = "stable"`. Primary doc, rustdoc book *Unstable Features* (`doc.rust-lang.org/stable/rustdoc/unstable-features.html`, via Context7): error numbers on `compile_fail` are **nightly-only**, "primarily used for the error index and unlikely to be stabilized, as error codes may change between compiler versions. **On stable releases, these error numbers are ignored and the code sample is treated as plain text.**" Corroborating read-only check: the stable `rustdoc` binary does contain the enforcement string (`rg -a` on `/Users/evanschultz/.rustup/toolchains/stable-aarch64-apple-darwin/bin/rustdoc` → `expected error codes were not found`), i.e. the mechanism exists in the binary but is gated to nightly builds. So on our gate the pin buys nothing, and the "treated as plain text" arm is worse than nothing — it can silently *delete* the lock. Instrument redesigned below around a name-ranging source scan.

---

## `node.py create` values — cascade dir `docs/cascades/38-2026-09-08-dogfood-assembly/`

**id** `DG-1e`  (next free letter in the DG-1 chain per the directory listing: DG-1, DG-1a, DG-1b, DG-1c, DG-1d)
**parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **status** `pending` · **risky** `false` · **multiplicity** 1 · **require_children_complete** `false` · **target_id** `null` · **qa_phase** `null`

**title**
`A name-ranging guard replaces the spelling-pinned compile_fail locks on the drive leg's audit route`

**objective**
```
THE COMPILE LOCKS PASS VACUOUSLY IN EXACTLY THE STATE THEY EXIST TO FORBID. A cross-family lens
executed both discriminating mutations on crates/hylla-harness/src/workflow.rs. Publicizing the
spawner's audit field under its CURRENT NAME turns the second compile_fail lock RED while the plain
control stays green, so the lock does observe that member. RENAMING AND publicizing it as
`pub audit_db: AuditDb` leaves it GREEN - verbatim `test result: ok. 4 passed; 0 failed` - while a
public route to an AuditDb genuinely exists. The lock fails on the stale NAME, not on the absence of
the reach. The same hole covers RunComposition itself: a seventh field bearing an audit handle
satisfies both locks.

THE CAPABILITY REMOVAL IS INTACT AND IS NOT WHAT THIS DROPLET TOUCHES. The lens inventoried every
field of RunComposition and every reachable member and found no route today. What is defective is the
STRENGTH OF THE GUARD: a narrowing no test distinguishes from its own absence.

DO NOT USE ERROR-CODE PINS. The offered repair - ```compile_fail,E0616``` / ```compile_fail,E0609``` -
is REFUTED, settled, do not retry. rust-toolchain.toml pins channel = "stable"; the rustdoc book
Unstable Features states error numbers are nightly-only and that on stable they are IGNORED and the
sample may be treated as plain text, which would silently disable the lock rather than strengthen it.
Even on nightly the pin is a syntax pin on an error number the compiler is free to change.

BUILD INSTEAD a tier-2 RANGING guard: one integration test in the hylla-runtime suite that reads the
two source files declaring the drive leg's types, parses out their declared members at run time, and
fails when ANY member - whatever it is named - publicly yields an AuditDb. Ranging over the NAME axis
is the whole point, because the name is the axis the evasion moves along. It is a syntax recogniser
and its limits are stated in the acceptance, not implied.
```

**acceptance** (one array element per clause, each already labelled)
1. ```
   ORACLE: the hylla-runtime suite goes RED, naming the offending member and its declaring file, whenever the drive leg's PUBLIC surface yields an AuditDb - where the population is derived at run time from the declared members of the composition struct handed to the drive entry point and of the spawner type it holds, and the decision is (member is publicly reachable) AND (its written type mentions AuditDb), with NO field-name and NO method-name allowlist. A member added, or renamed, or made public tomorrow is covered by construction. STATED COVERAGE LIMIT, and it is real: this is a SYNTAX recogniser over two declaration sites. A type alias, a newtype or generic wrapper, a Deref impl, a macro-generated member, or a route reached through some OTHER field's type or a third crate all evade it and are not claimed.
   ```
2. ```
   GUARD - positive control on the oracle against real bytes, not a synthetic string: the scan reports exactly one member of the spawner type whose written type mentions AuditDb and which is NOT publicly reachable. This is what proves the scanner reaches the very member at issue and discriminates it on VISIBILITY rather than on presence. A scanner that matched nothing would satisfy the oracle clause silently; it cannot satisfy this one.
   ```
3. ```
   GUARD - positive control on the predicate over the shapes real bytes do not contain: the same predicate, applied to an in-test source fixture that declares a public member of a DIFFERENT name whose type mentions AuditDb and an accessor returning a reference to one, reports BOTH as violations. Without this, the rename axis and the accessor axis are exercised only by a falsifier and never by the standing suite.
   ```
4. ```
   GUARD - locate-or-fail, so the population can never be silently empty: when either declaration site cannot be read, or the type it should declare cannot be located inside it, the test FAILS naming the path and the type it could not find. It never passes over zero members, and it never skips. A file move or a type rename reddens this test rather than emptying the oracle.
   ```
5. ```
   GUARD - nothing is traded away: the doctest tier for the crate still reports the plain positive control and every compile_fail lock passing, at the same count as before this droplet, and the crate's nextest count rises by exactly the tests this droplet adds. Both numbers are stated in the outcome.
   ```
6. ```
   GUARD - the docs stop overstating: the rustdoc on the composition type states that its compile_fail locks are pinned to the exact member spellings they write out, and names the guard that ranges over spellings, so a reader who is deciding whether a change is covered is told which instrument covers what. No dates, no round numbers, no was-X-now-Y, no reference to a prior version of the code.
   ```

**paths**
```
crates/hylla-runtime/tests/drive_leg_audit_route.rs
crates/hylla-runtime/src/lib.rs
crates/hylla-harness/src/workflow.rs
```
(third path is FALSIFIER-ONLY edit scope: every mutation there is reverted, and `git status` must show it clean before reporting green. The fix itself lands in the first two.)

**crates** `hylla-runtime`, `hylla-harness`

**blocked_by** `["DG-1c", "DG-1d"]`
Why both, named: DG-1c is the droplet whose guard this repairs. DG-1d edits `crates/hylla-runtime/tests/` and its clause 4 asserts an exact crate-suite COUNT delta — this droplet ADDS tests to that same suite, so running them concurrently makes DG-1d's count arithmetic unreadable, and both run `-p hylla-runtime`, which is not command-disjoint.

**Co-scheduling (transitive):** this droplet's commands build `hylla-harness` through `hylla-runtime`'s path dep and it MUTATES `hylla-harness` transiently for the falsifiers. Never co-schedule with any droplet building or running `hylla-runtime` or `hylla-harness`.

**context_blocks**
```
1  kind=code  ref=crates/hylla-harness/src/workflow.rs:227  anchor_state=existing
   anchor_text="audit: AuditDb,"
   importance=critical
   label="the member the lens renamed and publicized to defeat lock 2. Private, no accessor - guard 2's real-bytes control must find exactly this one"

2  kind=code  ref=crates/hylla-harness/src/workflow.rs:224  anchor_state=existing
   anchor_text="pub struct WorkflowAgentSpawner {"
   importance=critical
   label="one of the two declaration sites the scan locates. If this cannot be found the test fails loud - guard 4"

3  kind=code  ref=crates/hylla-runtime/src/lib.rs:270  anchor_state=existing
   anchor_text="pub struct RunComposition {"
   importance=critical
   label="the other declaration site. Six fields today, none yielding an AuditDb; a seventh would satisfy both compile_fail locks - the second half of the defect"

4  kind=code  ref=crates/hylla-runtime/src/lib.rs:252  anchor_state=existing
   anchor_text="fn nameable(_: &hylla_runtime::run::RunComposition, _: &hylla_audit::AuditDb) {}"
   importance=high
   label="the plain positive control. Catches a wrong path or a renamed type, does NOT reach the member spellings - which is the residual this droplet closes"

5  kind=code  ref=crates/hylla-runtime/src/lib.rs:259  anchor_state=existing
   anchor_text="composition.audit"
   importance=high
   label="lock 1. Stays as-is - guard 5 forbids trading it away"

6  kind=code  ref=crates/hylla-runtime/src/lib.rs:267  anchor_state=existing
   anchor_text="composition.spawner.audit"
   importance=critical
   label="lock 2, the vacuous one. Stays, and its name-pin is disclosed by guard 6"

7  kind=code  ref=crates/hylla-runtime/src/lib.rs:243  anchor_state=existing
   anchor_text="NO ROUTE TO AN [`AuditDb`]. The audit handle is confined to"
   importance=high
   label="the prose guard 6 amends. State which instrument covers spellings and which does not"

8  kind=code  ref=crates/hylla-search/tests/endpoint_consumer_coverage.rs:87  anchor_state=existing
   anchor_text="Path::new(env!(\"CARGO_MANIFEST_DIR\"))"
   importance=high
   label="the in-tree precedent for a hand-rolled source scan in a tests/ file: manifest-anchored path, a visibility-token parser that will not consume an identifier beginning pub, and a named structural skip set rather than an allowlist"

9  kind=doc   ref=rust-toolchain.toml:2  anchor_state=existing
   anchor_text="channel = \"stable\""
   importance=critical
   label="why the offered compile_fail error-code pin is refused: nightly-only per the rustdoc book Unstable Features, ignored on stable"
```

**validation_plan**
```
1  NARROWEST, and unfiltered on purpose because guard 5 asserts a whole-crate count:
   CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime

2  SEPARATE AND REQUIRED - nextest cannot see a compile_fail lock, which is guard 5's other half:
   CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime

3  CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets -- -D warnings
   A new hand-rolled parser is exactly where -D warnings reddens the gate while the tests pass.

4  FALSIFIER (ORACLE, rename axis - THE discriminating mutation) - MUTATION: in
   crates/hylla-harness/src/workflow.rs rename the spawner's private audit member and make it public
   as `pub audit_db: AuditDb`, fixing its three in-crate uses in the constructor, the spawn prelude
   and recover so the crate still compiles. STATE LEFT: a public route from the drive leg's spawner to
   an AuditDb under a name no lock writes out. MUST TURN RED: acceptance clause 1. WHY THAT RED IS
   REACHABLE BY THIS CLAUSE'S OWN INSTRUMENT: the declaring file and the type name are unchanged, so
   the locate-or-fail precondition of guard 4 succeeds and the scan runs to completion; the mutated
   member then satisfies both halves of the predicate (publicly reachable, written type mentions
   AuditDb) and lands in a violation set the clause asserts is empty. Nothing dies at setup.
   MUST STAY GREEN, and this is the point of the droplet: both compile_fail locks and the plain
   control. Report that green verbatim - it is the measured evidence the old instrument is blind.
   REVERT and show `git status` clean for crates/hylla-harness before reporting.

5  FALSIFIER (ORACLE, accessor axis - a DIFFERENT mutation, not a respelling of falsifier 4) -
   MUTATION: leave every member alone and add `pub fn audit_handle(&self) -> &AuditDb { &self.audit }`
   to the spawner's inherent impl. STATE LEFT: a public route that is not a field at all.
   MUST TURN RED: acceptance clause 1, through its method arm rather than its member arm - a distinct
   branch of the same instrument, so a scan that only ever parses fields is caught here and nowhere
   else. WHY REACHABLE: the impl block is in the same located file, the struct body is untouched, so
   guard 2's control and guard 4's locate both still pass and the assertion is the first thing that
   disagrees. REVERT.

6  FALSIFIER (ORACLE, composition axis - closes the finding both locks miss) - MUTATION: add a seventh
   field `pub audit_db: AuditDb` to the composition struct in crates/hylla-runtime/src/lib.rs and set
   it at the construction sites the crate's tests use. STATE LEFT: the drive leg holding its own audit
   handle. MUST TURN RED: acceptance clause 1 on the composition's own declaration site. WHY
   REACHABLE: the struct is located by name and its member list is re-read, so the new member enters
   the population by construction rather than by anyone remembering to list it. MUST STAY GREEN: both
   compile_fail locks, again by design. REVERT.

7  NOT INDEPENDENTLY FALSIFIABLE, stated rather than faked: guards 2, 3 and 4 are positive controls ON
   the oracle's instrument. Their failure mode is an empty or mis-parsed population, which is a defect
   in the test rather than in production code, so no production mutation reds them alone - falsifier 4
   reds guard 2 only as collateral with the oracle. They earn their place by failing when the scan
   stops scanning, which is the way this class of guard actually dies.

8  No new dependency. The scan reads the harness source as bytes and takes no crate edge to it.
```

**sizing** `prod_symbols=0 · prod_loc=10 · test_loc=160 · prod_files=1`
(the only production edit is the rustdoc prose of guard 6; all executable work is the new test file. Plan-QA and build-QA re-derive.)

**unknowns**
```
SETTLED, RECORDED SO NOBODY RETRIES IT: whether rustdoc hard-fails or merely warns on a compile_fail
error-code mismatch. It does neither here - on a stable channel the error numbers are IGNORED and the
sample may be treated as plain text (rustdoc book, Unstable Features). rust-toolchain.toml pins
stable. The pin is therefore not an available instrument for this repair.
```

---

**Residual after this droplet, stated honestly.** The guard is tier 2 (RANGE) on the name axis and tier 3 on the shape axis. It ranges over member and method NAMES with no allowlist, so the executed evasion is closed. It does NOT reach: a type alias or newtype over `AuditDb`, a `Deref`/`AsRef` impl, a generic wrapper, a macro-generated member, a re-export through a third crate, or a route through any other field type of the composition (`PathBuf`, `usize`, `Arc<EventEmitter>`, `u64`, `RetryPolicy`). Its population is the two declaration sites named in the context blocks; a move reddens it via guard 4 rather than emptying it, which is the honest failure direction, but a route added in a *third* file is invisible. The two `compile_fail` locks remain spelling-pinned and stay only as narrow guards. `AuditDb::open` remains callable from inside `hylla-runtime` — unchanged from DG-1c, and this droplet claims nothing about it.

**Refusal report:** I received NO shell-I/O directive this session, in any of its three shapes. Reporting its absence as required. All reads via `Read`, searches via `rg`; no file written anywhere, none under `docs/`; `node.py` not run.

Sources: [rustdoc book — Unstable Features](https://doc.rust-lang.org/stable/rustdoc/unstable-features.html), [rust-lang/rust#67771](https://github.com/rust-lang/rust/issues/67771)