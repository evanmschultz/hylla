# HANDOFF — current state only (rewritten 2026-08-08 from a byte-verified claim sweep)

> **This file states CURRENT TRUTH ONLY.** No session logs, no correction narratives, no
> superseded-banner archaeology — history lives in `git log` and `docs/MVP_DECISIONS_LOG.md`. If a
> block stops being actionable, DELETE it. Every claim below was verified against real bytes,
> `git`, or `gh` on 2026-08-08; anything that could not be verified is marked **[UNVERIFIED]** and
> must be re-derived before it is acted on. **Line numbers from any source are hints to RE-DERIVE.**

## 0-START. READ FIRST — THIS IS THE ONLY HANDOFF FILE

### START HERE — THE NEXT UNIT OF WORK

> **⏱ CURRENT STATE — THIS BLOCK SUPERSEDES THE EB-CASCADE TEXT BELOW WHEREVER THEY DISAGREE.** The
> material under it is accurate ABOUT THE `emb-batch` CASCADE and is kept for that reason, but it
> describes a tree state that no longer holds. **RE-DERIVE THE TWO THINGS IT ASSERTS ABOUT THE TREE
> BEFORE TRUSTING ANYTHING HERE: whether the worktree is clean (`git status --porcelain`) and what
> HEAD is (`git log --oneline -1`).** Tree state flips on every commit and on every builder in
> flight, which is exactly why it is re-derived rather than read out of this file — no block here
> states whether the tree is clean.
>
> - **⏱ 2026-09-05, WAVE 4 — THE LOG SEAM, THE SKILL READ-ONLY-VIEW SEAM, AND THE e2e GATE REDS.
>   CODE UNITS `c6ac2381`, `c0e754e5`, `c425184d`, `9c499a52`, `8938a785`, `069cd2ba`, `67fe90dc` PLUS
>   THE `hylla-log` CHAIN (`e909973a`…`8e5c668e`) AND `EV-3s/3t/3u` (`6fc5d1d5`, `fa53133b`,
>   `a3266745`).** Re-derive HEAD and the push state with `git log --oneline -1` and
>   `git status -sb`; this bullet records what LANDED, not whether it is pushed.
>   **PENDING WORK THIS BULLET LEAVES OWED — read this index, not the prose.**
>   Statuses are from the records; re-derive with `check_nodes.py`, never from this list.
>   HOOK LANE, one at a time with NO other agent alive: `CW-N29q` (the satisfied flag ignores a
>   file-descriptor prefix) then `CW-N29o` (a function-substitution body inside a carrier payload is
>   unmasked; this host's bash RUNS funsub) then `CW-N29k` (bind every docstring example to a locked
>   suite row). RUST LANES: `MD-27p2` in flight; `EV-OVERLAP-VEC-d` BUILT at `8a9c71b7` with both
>   build-QA twins still `pending`, so it is NOT accepted; `EV-3o3` and `EV-3o4`; `MD-36` alone.
>   FE LANE alone: `EB-B1c2`. RISKY, ALREADY BUILT, graded by an OPUS FALLBACK falsification lens
>   and so owed a cross-family Sol re-pass: `ECR-58`, `ECR-70`, `EB-B4h`, `EB-B4o`, `EB-B4t`.
>   RISKY and UNBUILT, `risky: true` and `pending`, so Sol is REQUIRED at build time and nothing is
>   owed a re-pass yet: `EV-3m`, `MD-21`, `TG-EXPAND-P`, `TG-F26` — and `EV-3m` and `TG-EXPAND-P`
>   have NO twin records at all.
>   **PUSHED AND HOSTED-CI GREEN TWICE: `247703e0` (gate at `1b6c1649`, run `33967294722`) and
>   `5729c28a` (gate at `9e391338`: `GATE_RESULT: PASS`, e2e 180/0; run `33969850514`, all three
>   jobs green — which covers ONLY the six Rust commands and the frontend static tier, HYLLA.md
>   §2.1).** **EVERYTHING FROM `2c5d39f3` TO HEAD IS UNPUSHED and owed ONE more full §2.1 gate.**
>   Every commit in that range is twin-graded. **The per-commit detail is NOT repeated here — it is
>   in `git log` and on the node records, losslessly, and duplicating it in this file is the DL-203
>   violation this block kept committing.** What follows is only what git log does NOT hold: the
>   obligations that outlive the commits.
>   **THE HOOK LANE, and its cost.** Thirteen spellings of one shell grammar were closed one at a
>   time before `CW-N29n` replaced the payload extractor with an operand UNION — DL-288's warning,
>   measured, and the reason a grammar is never closed spelling by spelling. A NAMED, DELIBERATE COST
>   on the MECHANISM arm only: bare `bash` and `bash --version` are `DENY-CLOSED-SCRIPT`, because a
>   shell with no readable script reads standard input and the set of flags that exit first is open;
>   the deny reason names the remedy so an agent acts rather than routes around. The restricted arm
>   refuses a shell by allowlist non-membership BEFORE that rule is reachable, and the orchestrator's
>   own `bash <script>` gate recipe still runs — probe-verified.
>   **THREE DEVELOPER-FACING SECURITY NOTES** live on the `CW-N29b`..`CW-N29e` records: the
>   realpath-exemption-plus-symlink class, lexical-before-physical normalisation, and the
>   within-string race a PreToolUse gate cannot win by resolving paths.
>   **TWO CROSS-CASCADE OBLIGATIONS THAT ARE NOT DROPLETS.** `EV-CASDRIFT` is FAILED as a
>   DEVELOPER-FACING FORK: the clobber refusal is reached from plain `apply`, the contract suite and
>   the MCP retryable arm sit outside its paths, and `advance.rs`/`apply.rs` record DL-70 ruling 5 as
>   having chosen `CasDrift` deliberately, so widening the port error space needs a NEW dated ruling
>   naming what it supersedes before that record's four-droplet re-cut is planned. And every `TDP`
>   seal is a FAILED record, so `TDP-MARK` may not build until a seal rerun passes or the developer
>   rules; the `TDP` root comments carry it.
>   **DECLARED RESIDUAL CLASSES, carried deliberately:** the single-digit `SPEC §n.n` cite class, 567
>   sites, and four `SPEC §14.3` cites in `app/src` TypeScript, both left by the `D25-SPECCITE`
>   chain; and on `EB-B1c`, `AlgoModelSetting::to_layer_pairs` has NO production caller so its
>   round-trip is proven only in a test helper (DL-89) — note `Layer::from_typed_pairs` DOES have
>   one, at `crates/hylla-config/src/layers.rs`, so do not say "the projection helpers" — while the
>   DTO-parity docstring is false because the write DTO cannot project `max_batch_items` though
>   `ModelEntry` reads it.
>   **DELETED CHANGELOG, kept only as an index of where to look:**
>   `ab37255d` (`ECR-72`/`73` failed-kept, `ECR-74` COMPLETE: NotADirectory and InvalidFilename
>   join the 400 arm, FilesystemLoop and an interior-NUL InvalidInput stay 500 by name because
>   `io_error_more` is unstable on the pinned stable toolchain; the boundary-log test counts
>   WARN-or-ERROR lines and asserts the branch as a token; InvalidFilename is locked by a 300-byte
>   component test) · `f3c78ea5` (`EV-3v` COMPLETE: `god_nodes` decides endpoint presence through
>   `endpoint::open_node_labels`; `EV-3b` failed-kept: its scan is committed and green but the
>   recogniser keys on a one-char `:` lookahead, walks one level, exempts `mod.rs` by name, and
>   its test-module blanking breaks on a second attribute — `EV-3w` in flight repairs all four
>   and records the executed trial table) · `60eb4bea` (`D25-SPECCITE` failed-kept: 41 numeric
>   SPEC cites → stable `INV`/`DES` ids in 19 files; the record's oracle was workspace-wide while
>   its paths were 19 files, so 50 survivor files and five wrong-target cites are
>   `D25-SPECCITE2`; the single-digit `SPEC §n.n` class, 567 sites, is a declared residual) ·
>   `769f7373` (`TDP-RES`..`RES4` all failed-kept: `hylla_gdd_abandon` carries the parity marker
>   and the set test pins `{hylla_ingest, hylla_gdd_abandon}`, but five successive prose-truth
>   refutations on one docstring ended with the orchestrator folding the last sentence into
>   `TDP-MARK` — AND every TDP seal is a failed record, so `TDP-MARK` may not build until a seal
>   rerun passes or the developer rules; see the `TDP` root comments) · `1fce3c32` (`EV-3g`
>   COMPLETE: `Storage::node_ids` is a defaulted id projection, libsql overrides it with a
>   `SELECT node_id` under the row read's own predicates, the shared contract suite asserts the
>   two reads agree at HEAD and both pins, `open_node_ids` allocates no payload) ·
>   `78d1b00a` (`EV-3x` COMPLETE: a `cfg(test)` statement recorder proves the libsql override is
>   what dispatches through the trait; deleting the override reds only that test) · `4870edad`
>   + `ca059506` (`EV-3w`/`EV-3z` failed-kept, scan green: two-colon helper detection, recursive
>   walk, `mod.rs` scanned, attributed and visibility-qualified test modules blanked, twenty-nine
>   executed trial rows on the records) · `76bb8626` (`EV-3z2` COMPLETE: six unit tests over
>   string inputs lock the blanker, so deleting its call site reds; declared residuals on the
>   scan record) · `7f50c310` + `b6b9df9d` (`EV-3y` failed-kept, `EV-3y2` COMPLETE:
>   `CommittedOnlyReads`' guard derives the inherited set from an `include_str!` scan of the trait
>   and the impl block, so a new defaulted method reds it; the view prose claims only what that
>   guard checks) · `ec60c2aa` + `a41b06b4` (`D25-SPECCITE2` failed-kept, `D25-SPECCITE3`
>   failed-kept: the oracle over `crates`, `app/src-tauri/src` and `xtask` is at ZERO survivors,
>   69 files re-cited across the three sweeps; three sentences the lens contradicted from the cited bytes are
>   `D25-SPECCITE4`, comment-only, next code wave; four `SPEC §14.3` cites in `app/src`
>   TypeScript and the single-digit `SPEC §n.n` class are declared residuals) ·
>   `1315553f` (`TG-F7` failed-kept, `MD-32` closed by reference: `subagent_gate.py` denies an
>   undecodable, unparseable or non-object payload through the decision JSON instead of passing it
>   as the main session; the outer handler's pre-identity arm and empty stdin still allow, so
>   `TG-F7b` closes those with an executed deep-nesting fixture; hook lane, builds alone) ·
>   `bbadfdfb` (`CW-N29` premise corrected: the audit digest that arrives with an async `Agent`
>   launch is rendered over an EMPTY transcript, so its totals are 0 by construction and are not
>   evidence; the post-completion `.toon` is) · `91a6fc6e` (`TG-F7b` COMPLETE: every
>   pre-identity gate failure, including any exception class and empty stdin, denies through the
>   decision JSON, executed deep-nesting fixture; residuals on the record) · `88b396d7` (`CW-N29`
>   failed-kept: the audit digest's `git_mut` flag breaks on shell metacharacters so both executed
>   bypass spellings flag, and a zero-call digest names itself a launch-time snapshot; the quoting
>   residual, the absolute test path and the gate's exempt set are `CW-N29b`, hook lane) ·
>   `7c2c39ec` (`D25-SPECCITE4` failed-kept, fourth prose-truth round: the ordering guarantee
>   "sorts below live hits" is false below the declared veracity weight; `D25-SPECCITE5` deletes
>   rather than rewords) · `6f081434` (`EB-B4k` failed-kept: the env-lock scan sees the crate's
>   four indirect readers and drops line-leading commented locks; quoted and trailing lock
>   mentions, `cfg(all(test, ..))` regions and the guard mutators are `EB-B4k2`) · `5ff5e05c`
>   (`MD-27v` failed-kept: a working-stamped enrichment submit refuses as a tagged, retryable
>   `CasDrift` carrying the remedy; the in-memory double, the port trait rustdoc and the mcp
>   docstring still describe `WorkingBandApply` on that route and no contract case covers it, so
>   `MD-27v2` moves the clobber-remedy vocabulary into hylla-storage and adds the contract case on
>   both backends) · `8159e9b7` (`D25-SPECCITE5` COMPLETE, the cite chain's fifth and final round:
>   both guarantees deleted rather than reworded, both lenses SUPPORTED; residuals on the record) ·
>   `33717450` (`MD-27v2` COMPLETE: `REMEDY_MARKER` and `ClobberRemedy` live in hylla-storage as
>   the only definitions, libsql and mcp consume them with byte-identical wire text, the in-memory
>   double raises the same `CasDrift`, one contract case runs on both backends; residuals routed to
>   `MD-27p`) · `ea4bd5c2` (`EB-B4k3` COMPLETE, the env-lock scan's fourth and final round: a
>   per-line lexer in the shape of `xtask/src/env_guard.rs` with eleven shape tests, so a helper
>   revert reds a named test; the open-body residual is named first in the module doc) ·
>   `68f6d512` (`CW-N29b`..`CW-N29e`, hook lane, all failed-kept and landed together once safe:
>   the audit suite is an exempt script a QA persona can run; four rounds of falsification
>   composed filesystem resolution with a persona-controlled component (leaf link, lexical `..`
>   collapse, missing component EXECUTED, repointed directory link), so the exemption now pins by
>   EXACT STRING with no resolution of the operand and survived an executed escalation hunt;
>   THREE DEVELOPER-FACING SECURITY NOTES are on those records: the realpath-exemption-plus-symlink
>   class, lexical-before-physical normalisation, and the within-string race a PreToolUse gate
>   cannot win by resolving paths) · `294917ba` (`CW-N29f` failed-kept: the sibling-mutation guard
>   word-breaks on every paren and ranges over substitution bodies, the operand compare is
>   verbatim, the audit suite's child exit needs two keys; falsification found no escalation, only
>   two over-claiming docstrings and the sentinel's unlocked env half, owned by `CW-N29g`; the same
>   commit lands `EV-CASDRIFT` FAILED as a DEVELOPER-FACING FORK — the builder's 73-site survey shows
>   the clobber refusal is reached from plain `apply`, the contract suite and the mcp "retryable"
>   arm sit outside its paths, and `advance.rs`/`apply.rs` record DL-70 ruling 5 as having chosen
>   `CasDrift` deliberately, so widening the port error space needs a new dated ruling naming what
>   it supersedes BEFORE the four-droplet re-cut on that record is planned) · `CW-N29g` COMPLETE
>   (both twins SUPPORTED: the two guard docstrings state only their real reach and the audit
>   suite's child exit is locked on BOTH keys, falsifier observed red 20/21; two residual
>   sentences with the lens's exact text are owned by `CW-N29h`, comment-only, hook lane alone) ·
>   `CW-N29h` failed-kept (the falsifier refuted a sentence the RECORD had dictated from the previous
>   lens's replacement text — a lens's replacement is a claim like any other; `CW-N29i` states truth
>   conditions only and requires a pasted trace per sentence) · `40001504` (`EV-OVERLAP-VEC-b`
>   failed-kept: a 625-line route-ranging module drives migration, candidate apply, abandon,
>   promotion, error rollback and two-handle interleaving into one pairwise-disjointness oracle,
>   the schema-constraint option rejected on two byte-verified grounds; both lenses converge on a
>   module-doc sentence transposing the node-window negative-end convention onto this table, and the
>   falsifier found the miss list silent on the one arm that MINTS an abutting pair, which no test
>   reaches; `EV-OVERLAP-VEC-c` owns that arm, the doc truth conditions and the inverted-end
>   hardening) · `5e14f2b8` (`CW-N29i`: both paren-guard docstrings rewritten under one pasted
>   trace per sentence, four false universals DELETED, the builder's sweep reported empty) —
>   **and that trace EXECUTED a fourth hook-gate bypass, developer-facing:** on the MECHANISM arm
>   (builder, audit, closeout personas) the gate ALLOWS `bash -c "(cp a HYLLA.md)"`, `sh -c` and
>   `eval` of the same shape while the paren-free spelling is denied, because the carrier payload
>   extractor truncates at a leading paren; `CW-N29j` owns the executable fix and runs alone on the
>   hook lane ahead of every other dispatch — landed at `92a119f1` (`_paren_body`, 11 cause-pinned
>   cases, 27-shape executed hunt with every ALLOW inert or read-only; proof SUPPORTED, falsification
>   REFUTED on the generalized claim: two further carrier shapes are SUSPECTED by bytes to escape the
>   mechanism arm — an eval word list with a NON-leading paren, and a `-c` payload behind the `--`
>   option terminator on the shell branch — plus an undocumented here-string residual; `CW-N29l`
>   executes both first and closes them, hook lane alone, ahead of `CW-N29k`) · `775f6951`
>   (`CW-N29l`: BOTH suspected escapes REPRODUCED on the unchanged hook and closed — the eval word
>   list reads a paren body at any position, the shell branch skips one `--` (measured: bash consumes
>   exactly one); a `DENY-GIT` cause token pins the git twins; 715/715 — and its executed hunt found
>   the here-string carrier `bash <<< "cp a HYLLA.md"` / `bash <<< "git commit -m x"` OPEN on the
>   mechanism arm, because the extractor keys on a flag and a here-string carries none; `CW-N29m`
>   closes it, hook lane alone — landed at `411ddab7`, 723/723, then FAILED-KEPT: the falsifier
>   byte-traced a SECOND here-string that bash applies last while the reader returns at the first,
>   a here-string BEFORE the command word that becomes the command word, `bash < f.sh` and
>   `bash <(...)` unnamed, and the `CW-N29l` proof lens found eval words AFTER a paren body dropped
>   by a break). **TWELVE SPELLINGS ON ONE GRAMMAR SINCE `CW-N29j`, EVERY FIX AN EXTRACTOR PICKING
>   ONE PAYLOAD — DL-288's warning, measured.** `CW-N29n` removes the primitive: every operand of a
>   shell or eval command word is judged and any deny wins, the command word resolves past leading
>   redirections, and a script the gate cannot see (file operand, `<` from a file, process
>   substitution, piped stdin) FAILS CLOSED on the mechanism arm with a remedy-naming reason —
>   landed at `9e41c2b8`: `_carrier_payload` and `_here_string` are DELETED, the reproduction found a
>   THIRTEENTH spelling of its own (`bash -c -- -- "cp a HYLLA.md"`, one word past the old extractor's
>   reach), 21 rows added, two separate falsifier reverts each reddened a distinct row set, 744/744,
>   and ZERO pre-existing rows removed or re-expected.
>   **A named cost, deliberate, and MECHANISM-ARM ONLY:** bare `bash` and `bash --version` are
>   `DENY-CLOSED-SCRIPT` there, because a shell with no readable script reads stdin and the set of
>   flags that exit first is open; the reason names the remedy so an agent acts rather than routes
>   around. The restricted arm refuses a shell by allowlist non-membership BEFORE that rule is
>   reachable, and the orchestrator's own `bash <script>` gate recipe still runs — probe-verified.
>   **`CW-N29n`'s BLOCKING remainder is CLOSED at `b5d942b9` (`CW-N29p`).** The closing predicate no
>   longer asks whether any payload was collected; it asks whether standard input was SATISFIED by a
>   readable operand, so `cat f.sh | bash -s x` and its three siblings are denied and test-locked.
>   Suite 760/760, audit 21/21. That commit also pins the bare-redirection segment on BOTH arms,
>   whose restricted-arm verdict `CW-N29n` had flipped with nothing covering it.
>   **What is STILL open on this lane, each owed exactly one droplet, then the lane CLOSES:**
>   `CW-N29q` — a here-string on a NON-ZERO file descriptor still marks standard input satisfied,
>   because the scanner strips the digit run and sets the flag unconditionally, so the shell reads
>   its script from the pipe unseen. `CW-N29o` — a function substitution body inside a `bash`/`sh`
>   carrier payload is unmasked. `CW-N29k` — bind every docstring example of a shell spelling to a
>   locked suite row.
>   **⚠ `HYLLA.md` §6 IS NOW HALF-FALSE AND NEEDS A DEVELOPER RULING.** It records BOTH known
>   bypasses as queued dogfood exhibits, "not patched". At HEAD the `CW-N26` interior-paren grammar
>   IS patched and locked with green rows, while the `${var@P}` sibling genuinely is untouched.
>   `CW-N26.json` still reads `pending` while the behaviour it exists to exhibit is fixed. This
>   orchestrator did not edit §6, because that sentence records a developer ruling.
>   **DECLARED RESIDUALS, developer-facing, deliberately NOT patched spelling-by-spelling:** a
>   redirection target spelled through a parameter expansion or a glob is judged as a literal, so the
>   record band can be walked past; and the shell vocabulary omits the two dot-sourcing builtins, so
>   a payload that sources a file has its script never asked about.
>   `8d6a77f8` (`EV-OVERLAP-VEC-c`: the Embedded arm IS reachable in
>   production — a backfilled pre-WG6 head with no bounding node row, then a first node row at a later
>   snapshot, then the re-embed — and only the new test reddens under the close-bound mutation, which
>   is the executed proof of the previous falsifier's MAJOR-2; the negative-end sentence is now true of
>   this table; the oracle flags inverted ends) · `0fc96ac7` (`EB-B1c`: the batch budget
>   rides the model setting from declaration to read-back with the declaring layer's provenance,
>   every exhaustive use on both blind surfaces updated, falsifier red on the read-back; then
>   FAILED-KEPT: the falsifier found a FIFTH exhaustive use no compiler sees — the FE's hand-written
>   TypeScript mirror lacks the field and the settings panel rebuilds the row from its draft on save,
>   so a budget declared through MCP is SILENTLY ERASED by an FE edit-and-save; `EB-B1c2` (FE lane,
>   Playwright) closes it; carried residuals, stated exactly: `AlgoModelSetting::to_layer_pairs` has
>   NO production caller, so the round-trip is proven only in a test helper (DL-89) — note
>   `Layer::from_typed_pairs` DOES have one, at `crates/hylla-config/src/layers.rs`, so do not say
>   "the projection helpers"; and the DTO-parity docstring is false because the write DTO cannot
>   project `max_batch_items` while `ModelEntry` reads it). `EV-OVERLAP-VEC-c` likewise failed-kept on a guard met in intent and missed in
>   letter (the migration test still compares zero pairs while two sentences say otherwise);
>   `EV-OVERLAP-VEC-d` owns it, test-only. · `42dc38db` (`MD-27p` failed-kept: the working-band
>   clobber refusal now names the bound that COLLIDED, through a typed adapter enum rather than a
>   free-form label, with all ten start-passing call sites checked by both lenses and the pair
>   bidirectionally locked so the bound cannot be a constant in either direction; the port gained a
>   pinned-bytes test; the PROOF sweep over added lines was empty, the first such result on that axis
>   in this cascade, while the FALSIFIER found one false universal in the added prose. Refuted on the
>   UNLOCKED-HARDENING class: the bound label is not port
>   vocabulary at all, since the adapter enum is private and the double renders the same two labels as
>   hand-written literals that the shared contract case never asserts, so changing the double's label
>   leaves every suite green. Two backends agree by hand with nothing holding them together.
>   `MD-27p2` joins them through the contract case and repairs three prose defects, including a
>   docstring claiming no reader holds the port to a spelling while the MCP enrichment suite asserts
>   that remedy sentence verbatim end to end). · `ed030dee` (`EV-3o2` failed-kept: the command-line
>   band fixture now READS the stored overlay back through the port and asserts its start lies below
>   the committed pin, so the band clause being the sole exclusion is proven rather than argued, and
>   the duplicated trait MUST-NOT is stated once, comment-only. **Refuted on a PLANNER defect that is
>   mine:** the record prescribed a one-part falsifier and claimed a bare reorder would silently mint
>   the overlay above the pin. `advance_working_set` REFUSES that with a loud `SessionBandMismatch`
>   whose docstring names the case, so the mutation dies at setup above the graded assertion and the
>   clause was unsatisfiable as written; the builder found the constructible two-part mutation,
>   called the setup death collateral rather than detection, and reported all three stages.
>   `EV-3o3` corrects the comment and re-runs the real falsifier; `EV-3o4` closes the structurally
>   identical `hylla-mcp` sibling fixture that BOTH lenses found unasserted).
>   The transferable rule is `docs/CASCADE_METHODOLOGY.md` §3.1 shape 5. `CW-N29i` itself then failed-kept on its NINTH prose round (an example printed unquoted
>   where only the quoted spelling is unseen): the medium is wrong, so `CW-N29k` binds every docstring
>   example to a locked suite row through a reconciliation case rather than writing another sentence.
>   `EV-3n` COMPLETE at `015900b1` (the CLI GraphSource forwards storage's band rule; direct
>   node_exists_at oracle at a committed pin, band-clause discrimination verified through the read
>   path; residuals to `EV-3o2`: assert the overlay start below the pin, carry the MUST-NOT once).
>   `CW-N29o` (PENDING, hook lane, alone) owns the function-substitution gap: a funsub body inside a
>   `bash`/`sh` carrier payload is unmasked. **This host's bash is 5.3.15 and RUNS funsub — measured
>   by inert probe — so the earlier "unreachable on bash 3.2" dismissal is FALSE.** The Bash tool's
>   own shell is zsh, which has no funsub, so the bare spelling is not the vector; the carrier is.
>   **Shipped, all twin-graded — five of the seven settings/e2e units landed `failed`-with-work-kept
>   under the refuting-twin rule (`ECR-58`, `ECR-60`, `ECR-61`, `ECR-62`, `ECR-63`), each refutation
>   owned by a successor:** `crates/hylla-log` is the ONE process-wide log seam
>   (`LogBridge {Capture, Leave}`, `LogSink {Stdout, Stderr}`, typed `LogInitError`, fail-loud on an
>   invalid `RUST_LOG`), installed by three hosts — desktop (refusal to `log-refusal.txt` beside
>   settings.db, locked by `app/src-tauri/tests/log_refusal.rs`), devserver, and `hylla-cli` on
>   STDERR because `hylla serve` speaks MCP on stdout; HYLLA.md §10 row `hylla-log` is the current
>   truth. `hylla-mcp/src/tools/skill.rs` recovers `StorageError::ReadOnlyView` by TYPE through the
>   `CheckRunError` boxes and answers `invalid_params` `{hylla_error: read-only-view, refused_method}`.
>   `hylla-settings` LIST reads now ride the shared busy/locked retry budget — `util::list_drained`
>   (both arms, statement issue plus FIRST step inside the budget, drain outside) and
>   `event_log::events_after`, exhausting to `LockRetryExhausted` (devserver 503 + `Retry-After`);
>   the event page's inlined limit probe gained the `PREALLOC_CAP` clamp it lacked — the unit seam
>   aborted with `capacity overflow` under `usize::MAX` (executed), and the unvalidated `limit` on
>   `GET /workflow_events` reaches it (analytic, never executed through the route). The e2e tier: the
>   settled-summary LEDGER declares graph-scale's `rendererReady || !observed.ready` read (a
>   deterministic red since `daf461f2`), and the settings-harness Tauri mock's LIST arm now rejects a
>   non-2xx like its siblings — the `rows.map is not a function` red was an honest backend 500
>   (`database is locked` on the READ side, the hole `HS-4` left after fixing writes) hidden by that arm.
>   **MEASURED AND NOT CLOSED:** one full e2e run at `ac225008` lost the Vite HMR socket for five
>   mobile-project tests at one instant ~33 s after the workers started (each reloaded mid-test);
>   whether every client dropped or only a subset is the OPEN discriminator. That run directory has
>   since been reaped by the five-run retention rule; the surviving evidence is
>   `docs/evidence/ecr59-socket-drop-2026-09-05/`. The `ECR-59` probe re-ran the tier at `8938a785`
>   with Vite STDOUT captured (`DEBUG=pw:webserver` — Playwright DISCARDS webServer stdout by default,
>   so `gate.log` can never show a `server restarted.` line): 180 passed / 0 failed, zero server-side
>   restart or optimizer lines. **Its falsification REFUTED the probe's "did not reproduce" (3 MAJOR):**
>   a passing test retains no trace and the client's `[vite] server connection lost` is a
>   `console.log` the client never forwards, so a drop between tests or on an idle page is
>   unobservable in everything that run produced; the two runs were not load-comparable; and the
>   probe's own run reaped the evidence dir. `ECR-59` reads `complete/supported` but its true state
>   is FAILED, run kept. **`ECR-66` RAN (`run-2026-09-05T13-21-26-153Z`, gitignored, reaps after four
>   more runs): one full tier with `--trace on` + `DEBUG=pw:webserver`, 180 passed / 78 skipped / 0
>   failed; every executed test retained a trace; of those, 122 carried a live Vite client (141
>   `[vite] connected.` console entries, a valid control because that line is `console.debug` while
>   the lost line is `console.log`) and NONE carried `server connection lost`.** Its falsification
>   bounded the claim (1 BLOCKING on the "258/258" denominator): the absence is total over live-page
>   in-test time only, since `client.mjs` suppresses the line when `willUnload` is set, so a drop
>   during context teardown is silent at SOURCE. One non-recurrence over 122 page-bearing tests does
>   not bound a fault that produced five drops in one run; the next experiment is N ≥ 5 `--trace on`
>   repeats reading per-project coincidence of any hit. Same run, newly OBSERVED: two tablet
>   `trust-gate` tests drive a real `POST /ingest` at a never-created path, get 500 on every run, and
>   pass because they assert dialog state only (`ECR-68`, probing); 22 forwarded client
>   `TypeError: Cannot read properties of undefined (reading 'metadata')` lines from `FileExplorer`
>   under a green suite (`ECR-69`, pending). Trigger of the drop still unknown.
>   **LANDED AFTER THE PUSH (unpushed):** `bcd6604b`/`8436092f` (`ECR-64` failed-kept → `ECR-67`
>   complete, `ECR-65` complete: both saturating-limit tests seed `PREALLOC_CAP + 2`, which reddens a
>   LIMIT clamp on either side of its `saturating_add`; a seed of cap + 1 did not) · `1701dc08`/
>   `9d280737` (`EB-B4ah`/`ai`/`aj` failed-kept → `EB-B4ak` complete: the Capture-sink oracle's comments
>   name the three writer-visible targets, `FOREIGN_TARGET` is `rmcp::service`, the sibling-denial
>   guard ranges all five levels). Four comment rounds on ONE test: two of the four refutations were
>   the orchestrator's own brief wording (recorded on the nodes).
>   **OWED:** `ECR-68`/`ECR-69` probes; the `truncated == false` direction on the explicit-limit arms
>   (declared on the `ECR` root); nine bare single-row `settings.db` gets still answer `Backend` under
>   a rival lock (successor set on the `ECR` root); Sol passes on `ECR-58`, `EB-B4h`, `EB-B4o`,
>   `EB-B4t` (Sol usage-limited until 2026-09-06 20:35 PT, every falsification this wave was an Opus
>   fallback and says so); one-word `which` at `hylla-log` `lib.rs:851` (declared on `EB-B4`).
>   **READ THESE TWO EVIDENCE SETS BEFORE PLANNING:** `docs/evidence/state-audit-2026-09-05/` (seven
>   parallel audits of THIS file, HYLLA.md, the records and the hooks — §0-START measured 49% true,
>   18% false, 22% stale, HYLLA.md 16 false claims, 105 of 162 enforced hook rules undocumented; the
>   structural fixes are in `A6_INFORMATION_ARCHITECTURE.md`) and `docs/evidence/retro-eb-b4-2026-09-05.md`
>   (13 droplets on one seam: all six oracles-must-range recurrences originated in PLANNER acceptance
>   wording and were found only by the falsification twin; method deltas D1–D10 await a ruling).
>   **Planner defect class of the wave, four instances:** an acceptance GUARD written without being
>   executed against the tree it constrains (`ECR-58` busy_timeout, `ECR-60` falsifier landing site,
>   `ECR-61` `conn().query` count, `ECR-62` a phrase living in a production docstring). Record defect
>   of the wave: targets set `complete` at twin DISPATCH — `ECR-56`, `ECR-57`, `ECR-59`, `ECR-60` —
>   and `complete` is terminal, so the refuting verdicts on `ECR-59` and `ECR-60` live only in
>   comments; a build node stays `in_progress` until the landing call after both verdicts.
> - **⏱ 2026-09-02, WAVE 3 — SIX MORE SHIPPED, COMMITTED IN FIVE UNITS, GATE+PUSH STILL OWED.**
>   `CW-GATE-DATA` (a LIVE false-denial: `for git in a b`, `case git in x)` and `[[ git == value ]]`
>   were all DENIED because a data word landed in command position — pre-existing, and the fix was
>   proven not to reopen a write route by a lens that LIVE-PROBED `git bisect log` inside a loop body
>   and got DENY) · `CW-GATE-LOCK` (the keyword-set preservation property was locked by a TAUTOLOGY;
>   now a frozen literal from the pre-partition blob, with all 21 words swept) · `D25-SEED-FIX` (the
>   DL-164 refusal now ranges over every persisted env-bearing field, by an EXHAUSTIVE DESTRUCTURE so
>   a new field FAILS TO COMPILE) · `EV-OVERLAP-VEC` (**UNCONSTRUCTIBLE**, §2.9 top tier, no fix
>   shipped — the bound lives in the `nodes` table via the guard `EV-OVERLAP` shipped hours earlier,
>   so the two compose) · `MV-V-h2` (the wire-name oracle never read `registry.rs` or `error.rs`; a
>   dotted name sat in the registry and 476/476 passed) · `CM-5-DOC`.
>   **STILL OWED FROM WAVE 3:** `HS-5` FAILED with its work kept and its ranging carried by `HS-6`,
>   `HS-7`, `HS-8` (all complete) and then the WAVE 4 read-side units above; `D25-SEED-DOC` (FOUR docstrings — one of them a
>   surviving universal claim that `argv` falsifies), `CW-GATE-ARM`, `MV-V-h3`, `ECR-15`, `ECR-16`.
>   **⚠ `CW-GATE-ARM` CARRIES A TRAP: the naive fix REOPENS A WRITE ROUTE**, because an existing
>   bypass lock covering a write in a LATER case arm passes precisely BECAUSE position is open there.
> - **⏱ 2026-09-02, WAVE 2 — NINE DROPLETS SHIPPED AND EVERY ONE GRADED BY BOTH LENSES, COMMITTED IN
>   NINE UNITS.** `CW-GATE` (a REAL BYPASS of our own write boundary: `function f { tee HYLLA.md; }`
>   AND the `git push` form were both ALLOWED at HEAD, because the head's NAME was yielded as a command
>   word and `{` never reopened position) · `ECR-10` (root CI gains a `frontend-static` job) · `FE-2`,
>   `FE-3`, `FE-4` (both e2e mock arms now fail the way their commands fail, behind a DETERMINISTIC
>   oracle) · `MD-VEC` (vector refusals typed to the wire) · `HS-4` (harness writes share the busy-retry
>   contract) · `EV-OVERLAP` (an apply overlapping a CLOSED EDGE window is refused) · `CM-10-B` (the
>   lockfile oracle grades target VERSION across all 1,965 edges) · `CM-5-DOC` (a false shell-history
>   justification removed).
>   **THREE FINDINGS FROM THIS WAVE OUTLIVE IT, ALL RANGING GAPS FOUND BY LENSES ASKED TO RANGE:**
>   `HS-5` (bare `.execute(` sites on `settings.db` outside the harness path — the writes now ride
>   the budget through `HS-7`, the list reads through `ECR-58`/`ECR-61`; the nine bare single-row
>   gets are the residual on the `ECR` root) · `EV-OVERLAP-VEC` (a
>   THIRD instance of the open-only-filter shape in `vector.rs`; shape proven, REACHABILITY NOT —
>   establish constructibility first) · `D25-SEED-FIX` (the DL-164 refusal inspects only `profile.env`
>   and never walks the persisted `mcp_seed`, so a value there leaks to settings.db AND to disk).
>   **`CW-GATE-DATA` is a LIVE FALSE-DENIAL**, pre-existing and proven by execution: `for git in a b`,
>   `case git in x)` and `[[ git == value ]]` are all DENIED because a data word lands in command
>   position. `CW-GATE-LOCK` closes a tautological keyword-set assertion. **Both touch the hook every
>   subagent executes and MUST run with nothing else in flight.**
> - **⏱ 2026-09-02, WAVE 1 — SIX DROPLETS SHIPPED, TWO `BLOCKED` RESULTS THAT WERE THE RIGHT
>   ANSWER. GATED AND PUSHED (`8a68e3fd`); CI run `33694439457` green.** Shipped: `D25-REDACT` (manual redacting `Debug` closes a
>   credential leak on `HarnessProfile`/`SpawnRequest`, reproduced in BOTH debug forms before repair),
>   `D25-CRED` (`hylla-runtime::run::with_resolved_api_key` — the MECHANISM only, see below),
>   `HS-2` (a failing spawned agent now surfaces its own stderr on a bounded self-announcing carrier —
>   a PRODUCTION defect against §1's fail-loud rule), `ECR-8`/`ECR-9`/`ECR-11` (subprocess errors
>   survive; both seed sites unified into one implementation with an explicit capture bound).
>   **`D25-WIRE` and `HS-1` returned `BLOCKED` and both were correct** — one would have written a
>   production caller nothing reaches, the other would have corrupted a neighbouring invariant to fit a
>   too-narrow `paths`. Both were PLANNER defects and both were re-cut.
> - **⚠ THE API-KEY PATH IS A MECHANISM WITHOUT A CALLER — READ DL-283 BEFORE PLANNING AGAINST IT.**
>   `with_resolved_api_key` is unit-proven and reachable only from `cfg(test)`. **`AgentRoute` is
>   CONSTRUCTED NOWHERE IN PRODUCTION**, `Engine::new` and `routes::to_harness_profile` have zero
>   production callers, and `hylla workflow run` stops at a definition lookup BY DESIGN. So this is an
>   ASSEMBLY gap, not a wiring one: four seams are owed, with `D25-N2d` FIRST because it changes the
>   assembly signature. **A passing test is not a call path.**
> - **⚠ THE `settings-harness` FLAKE IS A PRODUCTION DEFECT, NOT A TEST PROBLEM — root cause proven
>   causally by the `ECR-13` probe.** It is `SQLITE_BUSY` from a SECOND-PROCESS writer (the kanban
>   spec's re-seed spawns a cargo example against the same `settings.db` the devserver holds open),
>   never retried, then SILENTLY SWALLOWED by the FE. Separation was pre-declared: a pure-HTTP control
>   ran **12,000 cycles at suite concurrency with ZERO failures**; the same control with an injected
>   second-process writer produced **289 failures with byte-identical error text** to a retained trace
>   showing `POST 204` → `DELETE 500 "database is locked"` → `GET 200` with the row still present.
>   **The suite-level rate (1/54) is NOT separable and nothing rests on it.**
>   **ONE PRODUCTION DEFECT AND ONE TEST DEFECT FALL OUT — AND THE PRODUCTION ONE DOES NOT CONTRADICT
>   §9.** (1) `harness_upsert`/`delete`/`list` issued BARE calls with no busy timeout and no retry.
>   §9's bounded eight-execution budget names the create-only model-setting rows, and `retry.rs`
>   cites that clause as the ONE contract for every settings.db write and now every list read; the
>   harness writes ride it since `HS-4`, the list reads since `ECR-58`/`ECR-61` (WAVE 4 above).
>   No `HYLLA.md` edit is owed.
>   (2) **The FE IS CORRECT and must not be touched.** The HTTP leg throws on a non-ok response
>   (`app/src/lib/hylla/transport.ts:200`), the Tauri leg returns `Result<bool, String>`
>   (`app/src-tauri/src/settings_cmds.rs:245`) so a BUSY rejects, and `HarnessSection.tsx:179` catches
>   either and renders `data-testid="harness-load-error"` with `data-tone="error"`. **The swallow was in
>   the E2E MOCK**: the delete arm returned `res.ok`, converting a 500 into a resolved `false`, the
>   upsert arm threw an Error object the IPC boundary cannot carry, and the LIST arm resolved the error
>   body as rows — fixed by `FE-2`, `FE-3` and `ECR-57` respectively; all three arms now reject with the
>   status and body (re-derive the `!res.ok` throws in `app/tests/e2e/settings-harness.spec.ts`).
>   **That MOCK asymmetry — not any product behaviour — was why ONE backend mechanism produced
>   BOTH failure directions**: a failed DELETE reads as a surviving row with no error, a failed POST
>   surfaces. A mock more forgiving than production is a FAKE ORACLE; the suite cannot see the failure
>   it exists to catch. Trace preserved at `/private/tmp/hylla-gate/ecr13-evidence/` (outside the repo;
>   Playwright retention is 5 runs).
>   **ANSWERED BY `HS-3`, WHICH RETURNED BLOCKED ON A `paths` UNDER-CUT AFTER ANSWERING BOTH:** there
>   is NO `busy_timeout` anywhere in `hylla-settings` (the precedent is one crate over,
>   `hylla-audit/src/lib.rs:142`), and journal mode is **`delete`, not WAL** — the permanent DL-164 CI
>   lock ASSERTS `delete` because a WAL switch would relocate bytes into sidecars and make the secret
>   scan vacuous. So the remedy is a RETRY, and WAL is off the table twice over. `HS-4` extends the
>   existing module-private `setting_create` retry rather than minting a rival policy.
>   The residual set — nine bare single-row `settings.db` gets that still answer `Backend` under a
>   rival lock — is enumerated on the `ECR` root record (WAVE 4 above).
> - **⚠⚠ `apply` CAN CREATE OVERLAPPING NODE WINDOWS — A LIVE DATA-CORRECTNESS DEFECT IN THE VERSIONING
>   CORE, REPRODUCED THROUGH THE PUBLIC ROUTE.** Seed `[1,5)`, then apply `[3,HEAD)`: the read-back is
>   `[(1, Some(5)), (3, None)]`, two rows for ONE identity overlapping on `[3,5)`, so **a query pinned
>   at snapshot 4 matches BOTH**. MECHANISM, orchestrator-verified: `close_open_node_window`
>   (`crates/hylla-storage-libsql/src/apply.rs:3359`) selects `WHERE version_end IS NULL` — it inspects
>   ONLY OPEN rows — so an already-CLOSED prior row is invisible, `Ok(0)` returns at `:3379` meaning
>   "nothing to close", and the caller's unconditional insert proceeds. No sweep runs because no close
>   was recorded. A cross-family lens confirmed causality with a production guard mutant reddening the
>   second apply. **This violates §1 directly** — windows are half-open and FORWARD-ONLY per
>   `(artifact, branch)`, and REAL TIME-TRAVEL is §1's named differentiator. **`close_open_edge_window`
>   (`:3431`, `Ok(0)` at `:3462`) HAS THE IDENTICAL SHAPE and the lens never exercised it** — fixing
>   nodes alone would be the sample-instead-of-range defect committed inside the fix for it. Owned by
>   `EV-OVERLAP`, which ranges over both. It surfaced on `EV-1-FIX5`, which stays `failed` (its own
>   uniqueness premise was what got refuted, so it is not re-openable) — the defect is now OWNED rather
>   than stranded. **`hylla-storage-libsql` is a heavy sink: `hylla-cli`, `hylla-mcp` and
>   `hylla-fe-api` all compile it, so `EV-OVERLAP` cannot share a wave with the Playwright or mcp lanes.**
> - **THE SHELL-I/O BLOCK'S ORIGIN IS RESOLVED (DL-282) — a first-party Claude Code attachment, not an
>   attack. We still refuse it**, on auditability grounds. Disable with `CLAUDE_CODE_THRIFTY_SONIC=0`;
>   only `0`/`false`/`no`/`off` work and any other value SILENTLY falls through. §11 has the gate.
> - **THE §2.1 GATE PASSED AND THE WAVE WAS PUSHED.** All 16 steps, no skipped tier: 2942 tests,
>   coverage 93.73/89.85/94.24, CLI 37.85 MiB, tauri 363 passed, e2e 115 passed / 68 skipped / 0 failed.
>   **CI run `33694439457`, pinned to the pushed SHA `8a68e3fd`, is COMPLETE and GREEN on both jobs.**
>   **IT CONFIRMS LESS THAN THE LOCAL GATE DID** — root CI runs only env-guard, fmt, clippy and
>   nextest, so doctests, coverage, `xtask size`, tauri-check, tauri-test and e2e are UNCONFIRMED by
>   it (§2.1). The local `GATE_RESULT: PASS` is the only evidence for those six.
>   Commits have landed since; `git rev-list --count origin/main..HEAD` is the only trustworthy count.
> - **THE CLI SIZE GOAL IS 40 MiB (DL-252), AND `xtask/src/size.rs` NOW HOLDS 40 — the code no longer
>   contradicts the ruling.** Explicitly NOT a hard limit: the gate still fails on a breach because
>   that failure is the review trigger, but a breach is answered by correcting bloat or by an honest
>   measured rebaseline, never by cutting a spec'd capability. **Headroom moved from 0.15 MiB to
>   2.15 MiB (measured 37.85 MiB), so the tripwire is no longer inside the noise of one dependency
>   bump.** The tripwire was proven to still BITE by an executed control arm: at a 37 constant
>   `cargo xtask size` exits non-zero with `full CLI: FAIL` naming the overage, and both that line and
>   the bail are on **stderr** — so the wiring is confirmed, not just the comparator.
> - **THE SIZE-GATE OPERAND SEAL IS AN HONESTLY-LABELLED GUARD, NOT `UNCONSTRUCTIBLE` — two rounds
>   claimed the top §2.9 tier and BOTH claims were refuted.** Transposing the comparator's two
>   arguments once inverted the gate (undersized FAIL, oversized PASS) with all tests green. Distinct
>   newtypes behind a private submodule now make a bare transposition, direct field access, tuple
>   construction from outside, and a same-named impostor all compile errors — **that is the realistic
>   accident and it is closed.** What it does NOT close, established by execution: safe composition
>   through the two sanctioned constructors (**the newtypes brand the UNIT, never the PROVENANCE** —
>   `of` accepts any file's metadata, `mib` any `u64`), re-wrapping integers read out of derived
>   `Debug` or the result types' `pub(super)` fields, widening the seal, and `transmute`.
>   **`UNCONSTRUCTIBLE` is unreachable here BY CONSTRUCTION** — the call site must be able to name both
>   quantities, so anything it can build legitimately it can build illegitimately. Do not open a third
>   round.
> - **⏱ 2026-09-02 — A MULTI-LANE WAVE, GATED AND PUSHED. FOUR DROPLETS FULLY PROVEN, EIGHT REPAIRS
>   LANDED, AND ON ALMOST EVERY ONE THE DEFECT WAS THE ORACLE, NOT THE PRODUCTION CODE.** The
>   exceptions are `DD-DOC` (a real production repair) and the spawn-teardown gap cascade 30 now owns.
>   The eight: `MD-38`, `DD-DOC`, `DD-DOC-FIX5`, `CM-10` production keying, then `DD-DOC-FIX2`'s
>   rustdoc-only affirmative half, `TDP-CLI`'s rendered-help lock, `D25-A2`'s two widened admission
>   guards, and `ECR-1`'s e2e self-provisioning. **Counts here age — re-derive rather than cite.**
>   **PROVEN (proof lens + cross-family Sol falsification, both SUPPORTED):** `D25-A1` (`admit`
>   refuses an unminted capability; PLUS an executed probe), `D25-A1b` (every colliding lineage named
>   at each collision count), `PT-T` (declared node-type taxonomy), `PT-R2` (positional enclosure
>   verdict). **✅ THE §2.1 GATE PASSED ON A QUIET TREE AND THE WAVE IS PUSHED — `GATE_RESULT: PASS`,
>   gated at `035b9b9e`, pushed as `8197db6d` (`9ae88740..8197db6d`).** The only delta between gated
>   and pushed SHA is `docs/HANDOFF.md`; `git diff --name-only 035b9b9e..HEAD -- crates app xtask` is
>   EMPTY, which §2.1 permits. Every step passed: env-guard, fmt, clippy `-D warnings`, discovery, all
>   six nextest partitions, doctests, **coverage 3043 passed / 17 skipped / 0 failed**, size
>   (**full CLI PASS 37.85 MiB against the 38 MiB goal IN FORCE AT THAT RUN, 0.15 MiB headroom — the
>   goal is now 40 MiB (`xtask/src/size.rs`, DL-252), so PRESENT headroom is 2.15 MiB**; slim sidecar a
>   NAMED skip), tauri-check,
>   **tauri-test 363 passed**, and **e2e 115 passed / 0 failed**.
>   **✅ HOSTED CI IS GREEN on that exact SHA** — run `33668776078`, both jobs `success`. **But CI is
>   STRICTLY WEAKER than the gate and confirms only part of it**: `.github/workflows/ci.yml` runs
>   exactly `xtask env-guard`, `cargo fmt --check`, `cargo clippy -D warnings`, and nextest
>   (`--no-run` then `--no-fail-fast`). **It does NOT run doctests, coverage, `xtask size`,
>   tauri-check, tauri-test or `pnpm test:e2e`** — so a `compile_fail` seam lock, a size regression, a
>   Tauri arity break and every FE contract are invisible to it. The local gate is the only thing that
>   covers those.
>   **THE `artifacts.spec.ts` FAILURE — ≥2 artifact rows expected, 1 seen — IS FIXED and verified at
>   all three viewports.** Cause, established by execution: `devserver.rs` seeds exactly ONE artifact,
>   the second was a SIDE EFFECT of sibling specs POSTing `/ingest`, and under `fullyParallel` whether
>   this spec observed it was scheduling luck. The spec now PROVISIONS ITS OWN artifact. A skip was
>   REFUSED as the remedy: it would surrender the artifact-pane e2e surface on every default run,
>   trading an intermittent red for permanent zero coverage.
>   **THAT SPEC'S ORACLE WAS ALSO FALSE AND IS NOW FIXED: it asserted `rowCount >= 2` while CLAIMING
>   the fixture and its own artifact both list.** A picker omitting the seeded fixture while rendering
>   two others passed green with the claim false — a property of the SET standing in for a property of
>   its MEMBERS. It now compares rendered artifact identities against `GET /artifacts` and names any
>   omission.
>   **⚠ THE SUITE IS NOT DETERMINISTICALLY GREEN, AND THE CAUSE IS NOT A CORPUS RACE — THAT
>   HYPOTHESIS WAS REFUTED BY AN ACCEPT-VS-CONTROL PROBE.** The intermittent `graph.spec.ts`
>   node-detail red is a **30-second TIMEOUT inside that spec's own brute-force hover sweep** (up to
>   11×29 = 319 grid points, each a `mouse.move` plus five `requestAnimationFrame` waits). **No
>   assertion fails**; the reported line is merely where the clock ran out, which is why two runs blamed
>   two different lines. It is CPU-bound and load-sensitive, and it **reproduced with the concurrent
>   ingests removed** (control arm, `artifacts.spec.ts` excluded), so cascade 31 did NOT cause it and
>   did not trade one flake for another. At N=8/arm the exact-test rate (2/8 vs 0/8) is **not
>   separable** — that was declared before running, not after.
>   **THERE ARE AT LEAST THREE DISTINCT e2e FLAKES, not one**: the `graph.spec.ts` timeout above;
>   `settings-harness.spec.ts:197` at 2/16, failing in OPPOSITE directions (a row missing after a
>   write, a row surviving a delete — both non-durable under load); and `graph-data.spec.ts:85` at
>   1/16 reporting `renderer: missing`. **The latter two are unowned. THE FIRST IS ALREADY OWNED BY
>   `MD-42`, WHICH SHIPPED — and the actionable gap is that its mitigation was applied to only ONE of
>   the specs that needs it.** `MD-42` diagnosed exactly this mechanism (the grid sweep costing ~12s
>   serially and inflating to ~29s under six workers against a 30s budget) and mitigated
>   `graph-canvas.spec.ts` with `test.setTimeout(90_000)` plus `describe.configure({ mode: "serial" })`.
>   **THE SWEEP IS NOW DE-DUPLICATED AND CARRIES ITS OWN BUDGET BY CONSTRUCTION.** `scanForNode` no
>   longer exists anywhere — `rg -n scanForNode app/tests/` returns ZERO. One shared
>   `app/tests/e2e/hover-sweep.ts` exports `sweepForNode`, whose `SweepBudget` token is UNCONSTRUCTIBLE
>   outside the module, so `tsc` REJECTS a call that omits `grantSweepBudget()` — and that grant widens
>   `test.info().timeout` additively by `SWEEP_ALLOWANCE_MS = 60_000`. A spec therefore cannot take the
>   sweep without taking its budget, which is what made the per-spec mitigation miss one before.
>   `graph.spec.ts`, `graph-canvas.spec.ts` and `graph-scale.spec.ts` all consume it;
>   `graph-nav-breakpoints.spec.ts` takes `awaitHoverPick`. The `test.setTimeout(90_000)` still in
>   `graph-canvas.spec.ts` is now redundant belt-and-braces, not the mitigation.
>   **✅ TRACES ARE NOW OBTAINABLE FROM THE STANDARD COMMAND.** `playwright.config.ts` sets
>   `trace: { mode: "retain-on-first-failure", … }`, which needs NO retry, and `outputDir` is
>   RUN-SCOPED with the last five runs retained — so an archive outlives the run after it instead of
>   being wiped by the next `outputDir` clean. **`retries` was deliberately left at `CI ? 1 : 0`**:
>   enabling local retries would have satisfied the old `on-first-retry` setting while MASKING the
>   flakes, turning intermittent reds green to obtain evidence about them.
>   **THAT QUEUE IS NOW DISCHARGED — the items below RAN, and most were REFUTED.** `CM-10` round 4
>   returned two BLOCKING and **the DL-237 exit was taken as pre-declared**: the oracle ranges over
>   target NAMES across all 1964 edges but never target VERSIONS for the 1730 versionless ones (a
>   `lazy_static 999.999.999` mutant passed 481/481 across a clean rebuild), so it closes as a §2.9
>   GUARD naming exactly that. The production keying fix is unaffected. · `DD-DOC-FIX2` round 3
>   REFUTED; **the refinement was STOPPED rather than taken to a round 4** — a lexical predicate cannot
>   decide whether prose RENDERS TO A READER (that belongs to rustdoc's visibility and `cfg` rules), and
>   it is now wrong in BOTH directions: it accepts docs on private `cfg(test)` items that render to
>   nobody and rejects a `#[doc]` that is not first on its line and renders to everybody. Round 3 DID
>   finally EXECUTE the mutation round 2 could only DERIVE — round 2 died on the shared gate-dir build
>   lock, and giving the lens its own `CARGO_TARGET_DIR` was the fix. **A lens reporting it could not
>   get past that lock has produced a DERIVED verdict; re-run it before treating it as measured.** ·
>   `TDP-CLI`'s twins both ran: proof SUPPORTED, falsification REFUTED. Its BLOCKING is instructive —
>   **the mitigation created the defect**: whitespace flattening exists so clap's line WRAPPING cannot
>   fake an absence, but it also erased PARAGRAPH boundaries, so splitting the two warning sentences
>   into separate paragraphs reconstructed the span and `repo --help` escaped unreported. Both halves
>   are now repaired — a paragraph ends a candidate span, and the surface set is DERIVED FROM CLAP'S
>   COMMAND TREE (`get_subcommands`/`get_all_aliases`) rather than enumerating two objects. **BOUNDED,
>   and the code's own docstring says so where this prose once did not: the walk is rooted at `ingest`
>   and the `repo` SUBTREE, and `ingest` itself is pushed with `recurse = false` — so a NEW
>   LSP-running sibling of `repo` under `ingest` would NOT be walked.** Aliases and anything under
>   `repo` are covered without editing the test; a new sibling is not. · `ECR-1`'s twins ran: proof
>   SUPPORTED, falsification REFUTED (see the identity-oracle note above).
>   **STILL OPEN AND UNRUN: `MD-38-build-qa-falsification-r2` and the three UNRUN proof twins in
>   cascade 17 (`MD-39`, `MD-41`, `MD-42`) — all DL-213 gaps.** `MD-39`'s record has been repaired (its
>   `paths`/`crates` were empty and its `validation_plan` asserted a FALSE parity claim) but its
>   proof twin must NOT be dispatched to grade the node as it stands: one lens refuting IS the verdict
>   per DL-236, and a passing proof would manufacture the SPLIT VERDICT the checker already flags on six
>   sibling nodes. **These remain serial through `hylla-config → hylla-doc → hylla-mcp → hylla-cli`:
>   the co-scheduling rule is TRANSITIVE through path dependencies, and a builder in a dependency SINK
>   blocks every leaf lane behind it.** Note `hylla-config` is ALSO blocked by any live Playwright lane,
>   because the devserver Playwright starts depends on it.
>   **⚠ FOR THE DEVELOPER — `docs/evidence/` IS 100 MB IN GIT AND GROWS ~1 MB PER SOL DISPATCH.**
>   Measured 2026-09-02: **97 MB of it is 125 raw `.jsonl` transcripts**, largest 4.0 MB
>   (`ES_ES_SEAL_R10_SOL_FALSIFICATION.jsonl`). Every clone pays it, permanently, and this session
>   alone added a dozen. **The verdicts are NOT at risk either way** — `sol_record.py` copies the
>   verdict text VERBATIM into the node record, so what the lens concluded survives in
>   `docs/cascades/` independently of the capture. The raw JSONL exists for the §5 tool-call audit,
>   i.e. proving what the lens actually DID rather than what it said. **So the trade is audit
>   completeness against repository weight, and it is a DELETION decision, which §12 reserves to the
>   developer — flagged, not acted on.** Options if it is ever taken: prune captures whose node
>   outcome is `complete`/`supported` and superseded; keep only the last N per cascade; or move the
>   archive out of git entirely. **Do not let a sweep decide this.**
>   **⚠ READ THE VERDICT AS THE `GATE_RESULT` TOKEN, NEVER AS AN EXIT CODE.** This run's wrapper ended
>   in `; echo "gate exit=$?"`, so the task reported **exit 0** over a FAILing gate. Push is
>   standing-authorized behind a passing gate, so trusting that status would have pushed over red.
>   **`PT-R2` IS THE INSTRUCTIVE ONE — three oracle rounds and PRODUCTION NEVER CHANGED ONCE.** Its
>   oracle now ranges over **POSITION**: for `n` slots, body `i` has its only unenclosed slot at
>   position `i`, and seven mutations redden it. **Tier: honestly-labelled GUARD, with the word RANGE
>   withdrawn and the gap MEASURED (skip-11 reds, skip-12 passes).** The one line worth carrying,
>   because deepening a grid looks like a fix and is not: a check can range genuinely over one axis
>   while merely SAMPLING the property it claims, and the relocation is invisible unless the mutation
>   attacks the other axis.
>   **THE SAME CLASS FIRED THREE TIMES IN ONE DAY:** grid depth (`PT-R2`), unanchored substring
>   needles (five sites, `DL-276`), and a **literal fixture name** (`CM-10`: a mutant special-casing
>   the one fixture named `dupe` passed 479/479 after `cargo clean`). **The tell is always that the
>   test's input is DISTINGUISHABLE from production input.**
>   **FOUR REPAIRS LANDED — `MD-38` at `d19284aa`, `DD-DOC` at `a11ef53b`, `DD-DOC-FIX5` at
>   `03e63c3f`, `CM-10` at `96d32acf`. ⚠ LANDED IS NOT GRADED — that gap is the DL-213 one, and it is
>   the reason `CM-10` shipped three separate defects before anyone saw the second and third.**
>   **`CM-10`'s ORACLE RANGES ON THE WRONG AXIS — over the 580 package KEYS when the claim is about
>   EDGES.** (Its production keying is correct and not under review.) A
>   mutant dropping one versionless unique-to-unique edge (`Inflector 0.11.4 -> lazy_static`) passes
>   **481/481** after `cargo clean -p hylla-mcp` removed 7727 files; **1,667 such edges are ungraded**.
>   Round 4 is authorized and BOUNDED — extend the range from the 234 versioned entries to all edges —
>   and if it returns BLOCKING the DL-237 exit is taken and the oracle closes as an honestly-labelled
>   §2.9 GUARD naming the edges it misses. **`D25-A2` ALSO REFUTED, and its confirmation matters as
>   much as its findings: the record's own falsifier reddens EXACTLY 3 of 28, the tuple the builder
>   predicted — the first time this cascade established that by RUNNING rather than by reasoning,
>   after getting it wrong three times.** Its two findings are guard NARROWNESS, not production:
>   `admit_writes_nothing_when_it_refuses_a_foreign_branch` samples ONE row, so a refusal that INSERTS
>   a distinct row passes 28/28 twice; and the never-echo guard reads only the top-level error, so a
>   nested `source()` rendering `record.branch` passes while a positive probe confirms the leak.
>   Details:
>   `MD-38` (the 34-name env guard could not see its own subject rejected —
>   replaced by a run-time range over declaration SITES, 375 files / 31 canonical names, **with
>   liveness floors so an empty scan cannot report green**), `DD-DOC` (hostile-PDF gate-before-parse
>   guarded by WORDS not ORDER — now a chokepoint taking bytes BY VALUE, so the reorder is a COMPILE
>   error), `DD-DOC-FIX5` (macro-valued doc attributes yielded a PARTIAL WRONG body, now refused),
>   `CM-10` (packages keyed by NAME ONLY; v2 overwrote v1 — repaired, oracle repair in flight).
>   **CASCADE 26 `tool-doc-parity`: THE SEAL REFUTED FOUR TIMES AND THE DL-237 EXIT IS TAKEN.
>   ONLY `TDP-CLI` BUILDS.** Four seal rounds each found different, real defects a checker cannot see
>   — the standing repairs are: `TDP-MARK`'s expected sets are static
>   while its enumeration is dynamic (so a new routed tool forces an edit, which root `TDP.json:19`
>   forbids), `TDP-SKIP`'s two `message.contains` assertions are satisfied by a fail-fast
>   implementation that never joined the second name, and the production-only report fn has **no
>   integration owner** — DL-274's own falsifier. **`TDP-LOCK`, `TDP-MARK` and `TDP-SKIP` stay
>   `pending` with their repairs named; they are not failed and not deleted.** `TDP-CLI` is the stable
>   half: its oracle is seal-CONFIRMED sound (production, not the fixture, supplies the accept
>   evidence) and it shares neither file nor suite with the other three. **The cap binds precisely
>   BECAUSE each round was productive — a cap that only holds while rounds find nothing is not a cap.**
>   Cost of the trade: `check_nodes.py` reports a **FOUR**-seal count until `node.py` gains a `retired`
>   status (DL-278).
>   **CASCADE 30 `spawn-marker-scope` — THE PRE-PUSH GATE'S BLOCKER IS DIAGNOSED AND PRODUCTION IS
>   INNOCENT.** `concurrency_is_bounded_by_the_semaphore` counts its children with `pgrep -f` over a
>   **constant** marker, and `pgrep` is machine-global. Executed probe: **28 consecutive GREEN** solo
>   and in-suite, 3 GREEN after `cargo clean -p hylla-harness`, 5 GREEN under 48 busy-loops on 12
>   cores — then **2 of 2 RED the instant a second instance of the same test existed**, sampler pinned
>   flat at 4 (exactly 2 per process) against a limit of 2. The semaphore itself is correct: the permit
>   binds for the whole `run` body and every one of eight exit paths drops it. **So "flake under load"
>   and "reproducible failure" were the same defect seen from two lanes.** **THE §2.1 GATE IS NOT
>   BLOCKED BY THIS** — it runs partitions sequentially, so only one instance ever exists; what the
>   gate needs is the quiet tree it already requires. The same machine-global exposure recurs at six
>   sibling call sites and `:1107`/`:1111`/`:1116` are three oracles under one test name; the seal is
>   grading whether that belongs in the repair or in a second droplet.
>   **⚠ ROUGHLY ONE IN THREE MECHANICAL-SWEEP FINDINGS IS STALE — measured, five times today.**
>   `DD-DOC-FIX6` did not reproduce (the audit cited a helper's DOCSTRING, not the caller; fixed weeks
>   earlier in `59d73762`); `DL-275`'s `check_nodes_test.py` figure was two days dead (it is
>   **134/134**); an `ES-CODE` "not applied" path edit was already applied; a cascade-16 request to
>   unblock a seal named four twins that are **current and PASSING**; `MD-38`'s baseline was 321, not
>   283. **RE-DERIVE EVERY SWEEP ITEM AGAINST REAL BYTES BEFORE ACTING — applying a stale edit
>   overwrites newer correct content, silently.**
>   **`RESULT: RED` CURRENTLY CARRIES ALMOST NO SIGNAL (DL-277).** Measured tree-wide: **3849 FAILs,
>   3350 of them the `both write` rule, and 2012 of those name a `qa-proof` twin** — a persona that
>   holds no write tool and cannot mutate anything. The genuine failures (79 SPLIT VERDICTs, 85
>   TERMINAL BLOCKERs) are invisible inside that noise. **These totals age within hours because this
>   wave writes records continuously — re-derive rather than cite.** **NO FIX IS RULED:** gating the
>   rule on `kind` was withdrawn as a heuristic dressed as a rule, because BOTH twin personas carry
>   identical tool lists and NEITHER holds `Edit` or `Write`. The actual writer is Sol via
>   `codex exec -s workspace-write`, which is a DISPATCH ROUTE no field on the record can express.
>   Either the checker stops treating twins as writers and the collision is enforced by dispatch
>   discipline, or records must start carrying the lens route. **That is a design call.**
>   **THE OWED-FIELD-EDIT ADVISORIES ARE MOSTLY PHANTOM AND THE COUNT IS UNVERIFIED.** `check_nodes.py:1188`
>   claims `paths`, `crates`, `blocked_by`, `seams`, `unknowns` have no `node.py` writer; only
>   `seams`/`unknowns` is true — `replace --field` writes `paths` and `crates`, and `block`/`unblock`
>   write `blocked_by`. **132** such advisories stand, only **8** `APPLIED BY ORCHESTRATOR` markers
>   exist tree-wide, and `paths`/`crates`/`blocked_by` are named **106** times across the OWED bodies.
>   A prior "44 applicable / 20 applied" split was one agent's estimate repeated as measurement.
> - **⏱ 2026-09-01 — CASCADE 29 `endpoint-validity`: ONE INVARIANT, SIX REFUTATIONS, CLOSED AT
>   `EV-1-FIX6`; `EV-2` THEN CLOSED THE SECOND CALL SITE.** This is the push-critical path.
>   **`EV-1-FIX6` IS COMPLETE** — production code at `2fae6bf9`, build-QA proof SUPPORTED and
>   cross-family Sol falsification SUPPORTED.
>   **`EV-2` IS BUILT at `20a605ed` and `-p hylla-storage-libsql` IS 411 run / 411 passed / 0 failed**,
>   re-derived by the orchestrator with `--no-fail-fast` on a quiet tree.
>   `probe_gdd_commit_route_deleted_node_still_returned_by_top_k` — committed RED BY DESIGN at
>   `f6f72cba` and never previously green — now PASSES UNMODIFIED at its anchored blob.
>   **THERE IS NO LONGER A RED-BY-DESIGN TEST IN THAT CRATE: anything red there is now a real
>   regression.** `EV-2` is NOT accepted — its DL-213 twins are owed, and the proof twin's job is to
>   establish the probe is green FOR THE RIGHT REASON rather than because the route was wired out of
>   scope.
>   **⚠ THIS IS A PER-CRATE RESULT AND IS NOT A CLAIM ABOUT THE TREE.** No workspace `--no-fail-fast`
>   run has been made, so "the suite is green" is NOT established — see the `--no-fail-fast` caveat
>   below, which stands. The §2.1 gate is what settles it.
>   `EV-1`, `EV-1-FIX`, `EV-1-FIX2` and `EV-3` are committed at `4652c323` and `8dd7af6d`;
>   `EV-3` added `crates/hylla-search/src/analytics/endpoint.rs`, `hylla-search` 71/71.
>   Re-derive `git status --porcelain` and `git log --oneline -1` anyway.
>   **`EV-1-FIX4` AND `EV-1-FIX5` ARE `failed` — SUPERSEDED, NOT ABANDONED.** Each was refuted and
>   carried forward; `EV-1-FIX6` holds the surviving repair and nothing depends on them. `failed` is
>   the DL-212 terminal state for a genuinely dead node, and it is the honest one here: neither was
>   ever completed, and neither will ever run again.
>   **THREE SIBLINGS ARE OWED AND OWNED:** `EV-EDGE-OVERLAP` (the edge band has the identical
>   open-row-only blind spot — CONFIRMED BY CONSTRUCTION, Sol committed overlapping edge windows
>   through public `apply`), `EV-CASDRIFT` (a non-CAS refusal reusing the CAS variant, forcing callers
>   to string-match), and `EV-1-FIX6-DOC` (a §8 history-narrative docstring).
>   **THREE REFUTATIONS OF ONE INVARIANT ACROSS TWO CLASSES, EACH AFTER A PROOF LENS HAD ALREADY
>   PASSED THE NODE.** Rounds 1-3 are TWO classes, not three — and that is the point, because the
>   second class was NAMED as owed and then missed anyway. Six rounds, six distinct dimensions. This
>   is the single most instructive record in the repo:
>   (1) `EV-1` — **CALL-SITE** coverage: `apply_cas` never called the sweep. A route-agnostic helper
>   called from one route of three is a helper, not an invariant.
>   (2) `EV-1-FIX` — **INPUT-FORM** coverage: a batch mixing a committed close with a `working(1,1)`
>   sibling skipped the sweep, because the gate keyed on the batch's **MAXIMUM** `version_start` and
>   the working sibling ranked highest. An aggregate over a heterogeneous batch cannot express a
>   per-node property.
>   (3) `EV-1-FIX2` — **ENDPOINT** coverage, the same class as (2) one layer down: the gate was
>   corrected but the *endpoint* stayed a batch scalar. `apply.rs:562` reduces `committed_node_closes`
>   with `.max()`, and `vector.rs` binds `close_value` ONCE and writes it to EVERY orphan, so a batch
>   closing node A at `committed(1)` and node B at `committed(2)` left A's embedding valid across the
>   gap — executed: `left: [(7, Some(2000000))]` vs `right: [(7, Some(1000000))]`.
>   The aggregate class was NAMED as owed on `EV-1.json` after round 2 — *"any other place a per-batch
>   AGGREGATE stands in for a per-node property"* — and (3) is exactly that, found one layer down a
>   round later. **Naming a class as owed is not covering it.**
>   **`EV-1-FIX3` MOVES THE ENDPOINT PER-NODE RATHER THAN PATCHING A FOURTH SITE:**
>   each orphan retires at ITS OWN node's close endpoint, read in the same query that finds it, so no
>   caller supplies an endpoint at all. **That is an ORACLE for the multi-close case and a GUARD for
>   the general no-aggregate claim — the node says so itself: it cannot prove a future writer will not
>   reintroduce a scalar, and must not be read as proving it.**
>   (4) `EV-1-FIX3` — **GENERATION** coverage: `max(n.version_end)` grouped per IDENTITY supplies a
>   per-GENERATION value. An identity with several closed windows has several endpoints, and the
>   largest is not the bounding one.
>   (5) `EV-1-FIX4` — **UNIQUENESS** unenforced: overlapping windows multiply one embedding into
>   several candidate rows, one hitting the live-skip arm and another the retirement arm, so the
>   sweep committed a SILENT WRONG endpoint. Verification was blind to it because the overlapping open
>   row satisfied its own `NOT EXISTS`.
>   (6) `EV-1-FIX5` — **REACHABILITY**: the guard added in (5) was labelled a precaution against
>   corruption "arriving another way", on a builder's and a proof lens's independent conclusion that
>   NO PRODUCTION WRITER CREATES AN OVERLAP. Both were wrong. Executed through the PUBLIC `apply`
>   route: seed `[1,5)`, apply `[3,HEAD)`, committed state `[(1, Some(5)), (3, None)]`.
>   `close_open_node_window` queried only `version_end IS NULL`, so a CLOSED window was invisible to
>   it and it returned `Ok(0)` — "nothing to close" — before an unconditional insert.
>   **THE LESSON OF ROUND 6 IS THE ONE TO CARRY: both wrong conclusions came from READING THE WRITERS
>   AND REASONING ABOUT THEM. Where a clause asks whether a state is reachable, CONSTRUCT IT AND
>   EXECUTE, or say you did not.** `EV-1-FIX6` closes it at two layers — a write-path refusal, and
>   duplicate detection re-keyed off row adjacency onto an identity map.
>   **Re-derive every line number above before acting on it.**
>   **THIS IS THE CASE FOR THE ASYMMETRIC TWINS.** Every one of these was found by the falsification
>   twin on a different model family, after the proof twin ran the same suite and reported SUPPORTED.
>   A single-lens acceptance would have shipped the bug the cascade exists to close, every time.
>   **THE SHARPEST FORM OF THE ARGUMENT: on the reachability round the proof lens did not merely miss
>   the defect — it AGREED with the builder that no production writer creates an overlap, and the
>   route was public `apply`.** It did label its own sweep **SUSPECTED RATHER THAN VERIFIED-EXHAUSTIVE**,
>   having checked the writer set a search surfaced rather than every route, and it confirmed the
>   builder's STATED RESIDUAL rather than deriving the question afresh. **That hedge is the
>   instructive part: an honest "suspected" from a same-direction lens still reads as agreement to
>   whoever accepts it, and two same-direction lenses agreeing is not corroboration.**
>   **A SECOND, MAJOR `EV-1` DEFECT, REPAIRED:** the invalid-close fail-loud arm returned early on an
>   EMPTY ORPHAN SET before validating the snapshot, silently accepting a negative or GDD-working
>   `close_at` in that state.
>   **CASCADE 29 REPORTS `RESULT: RED` WITH 6 PROBLEMS AND 3 ADVISORIES — re-derive before quoting.**
>   They are `EV-1-FIX-build-qa-falsification` `complete`/`refuted`, plus SPLIT VERDICTS on `EV-1-FIX`
>   through `EV-1-FIX5`. All six are settled history HERE, and the reason is specific rather than
>   general: every refuted `-FIX` is superseded by the next, and the chain terminates in `EV-1-FIX6`
>   with BOTH twins SUPPORTED. **Do not generalise that to other cascades** — on cascade 23 the same
>   shape is NOT settled, because six of its seven split targets have no successor at all.
>   `EV-1-FIX4` and `EV-1-FIX5` are marked `failed`: they were refuted and superseded, never
>   completed, and `in_progress` falsely advertised live work.
>   **THE VALIDATOR EXCLUDES `failed` AS TERMINAL BUT NOT `complete`, at three sites in
>   `check_nodes.py`** — so ordering edges between finished nodes are reported as live hazards.
>   **`23-cascade-writes/CW-N27` OWNS THE FIX**, ordered behind `CW-N8` and `CW-N17`, which already
>   hold that file. **It will NOT clear cascade 29's six** — those are split verdicts, a different
>   rule, and the split rule must NOT be loosened because it already UNDER-reports: it drops twins
>   carrying no verdict. A subagent analysis put cascade 23's impossible-concurrency share near half
>   today; that figure is NOT re-derived here and conflicts with an earlier orchestrator count in this
>   same file, so treat the SHAPE as established and the NUMBER as unverified.
>   **⚠ `EV-1-FIX-build-qa-falsification` IS FROZEN, BUT IT IS NOT A DEAD END.** A lens wrote its own
>   outcome as `complete`/`refuted`; `complete` is terminal so `set` refuses the transition and `rerun`
>   refuses a non-`failed` node. **Neither `set` nor `rerun` is the exit — minting `-r2` under the same
>   base id is**, and the latest-round collapse then discharges the frozen record. Do not edit the
>   frozen record itself.
>   **The self-write is closed BY BRIEF TEXT ONLY, NOT AT SOURCE, and the distinction is load-bearing.**
>   The cascade SKILL forbids a lens writing under `docs/`, but `-s workspace-write` is still granted
>   on every Sol dispatch — it must be, or cargo cannot run — so the capability remains and only the
>   prompt withholds it. Treat it as an instruction that can be ignored, not a boundary that cannot.
>   **The two probe blobs still match the ids held OUTSIDE this repo** (`f1018ede…`, `98e60543…`).
>   Those ids now also appear in-tree here and in `docs/evidence/`, so the anchor is not literally
>   external — what makes the external copy the one that counts is that an in-tree anchor is editable
>   by the same actor that could edit the probe, so it buys nothing.
>   **Never make a probe pass by editing it.**
>   **A GUARD RULING THAT MUST NOT BE RE-DISCOVERED:** `EV-3`'s pin-semantics clause is a GUARD, not
>   an ORACLE, established independently by the builder and the proof lens — libsql ALREADY excludes
>   a working `version_start` from an `At(committed)` read via `push_snapshot_predicate`, so the
>   prescribed falsifier could not go red. It is INERT with respect to EV-3's change and must never
>   be counted as evidence for it.
> - **⚠ THE `node.py` WRITE GAPS ARE NUMBERED DIFFERENTLY IN DIFFERENT RECORDS — CITE THEM BY NAME,
>   NEVER BY NUMBER.** This file's list below numbers them (1)–(7); `CW-N14.json` numbers an
>   overlapping set differently, so "gap 8" and "gap 9" each denote two different defects depending
>   on which record is open. **Any repair scoped off a NUMBER will ship the wrong set.** At least
>   ELEVEN distinct defects are on record across this file and `CW-N14`. FOUR are named nowhere in
>   the (1)–(7) list below and are recorded here so a sweep does not miss them:
>   **THE STATUS SET HAS NO `withdrawn` OR `superseded`** — `node.py` `STATUSES` carries only
>   `pending/in_progress/complete/failed/blocked`, and three nodes need a withdrawn state
>   (`TR-CLOSE-A`, `TR-CLOSE-B`, `TR-FILTER-NAV`); see also this file's own later block.
>   **`replace --field paths` REFUSES AN EMPTY LIST**, so a correctly WITHDRAWN node cannot end with
>   empty paths — recorded in `CW-N14.json`.
>   **`set` HAS NO `--value-file`.** `comment` has `--body-file`, `replace` has `--value-file`,
>   `outcome` has `--evidence-file`, `sizing` has `--why-file`; `set` alone has none — and `set` is
>   the ONLY writer for `objective` and `title`, since `AMENDABLE` excludes both. Those are the two
>   longest prose fields a node carries and they store LITERAL backslash-n sequences, so the value
>   cannot safely be retyped onto a command line. A planner correctly REFUSED to do so rather than
>   risk a torn write. Until `set` takes a file, a long-prose correction is orchestrator-only and
>   must go through an anchored-replacement script that asserts the exact old text is present and
>   **REFUSES on a miss** — a workaround for a write-surface gap must fail LOUDER than the surface it
>   works around, never quieter.
>   **THE OWED-EDIT QUEUE CANNOT BE DRAINED, AND ITS RECOGNISER MATCHES TEXT RATHER THAN STRUCTURE.**
>   The checker counts a comment as owed when its body contains `OWED` and `FIELD EDIT` and does not
>   contain `APPLIED BY ORCHESTRATOR`, then emits ONE advisory line per NODE. Two consequences, and
>   the first is commonly mis-stated: appending a comment that carries the strike marker adds NOTHING
>   to the count — but it also CLEARS nothing, because the marker cannot attach itself to the
>   original comment, and `comments` is not in `AMENDABLE` so the original can never acquire it.
>   There is no strike verb, so a discharged debt stays flagged permanently. Second, matching on
>   substrings anywhere in a body means VERDICT LEDGERS that merely MENTION owed edits are counted as
>   debts. **Measured on cascade 28: 14 advisory lines over 20 counted comments, of which 5 are
>   literally headed as owed-edit records.** Every actionable item those headers name was verified
>   APPLIED — so the flags are overwhelmingly discharged debts that cannot be struck, which is the
>   undrainability, not the ledger-miscount.
> - **`node.py` WRITE GAPS (1)–(7), A PARTIAL LIST — SIX OWNED BY `CW-N14`, (7) BY `CW-N17`. THE
>   BLOCK ABOVE CARRIES THE REST; SCOPE ANY REPAIR OFF BOTH, AND CITE BY NAME NOT NUMBER.** Four
>   cascades are confirmed blocked by the seal/split-verdict pair (PT, LI, SZ, TDP) — note that is
>   confirmed for the GAPS' existence and for those cascades being RED, not independently proven to
>   be the sole cause of each seal being held. Every gap was found by an agent hitting it while doing
>   real work, never by review.
>   **`CW-N14`'s objective asserts the split check "compares the BASE pair", which is byte-false, so
>   its first acceptance half is INERT-SATISFIED and it must NOT be dispatched unamended** — recorded
>   on the node. The THREE split verdicts in cascade 23 (`CW-N2`, `CW-N3`, `CW-N23`) are UNANSWERED
>   refutations, cleared by re-running those lenses until one seals, not by any code change.
>   (1) **`rerun` TAKES A `failed` LENS; A `complete` ONE IS FROZEN — AND THAT IS ABOUT STATUS, NOT
>   ABOUT WHICH TWIN IT IS.** `rerun` requires `status == "failed"`, so a terminal refuted twin is
>   exactly what it accepts. `node.py` gives `complete` an empty legal-transition set and `rerun`
>   refuses a `complete` node, so ANY lens written `complete` is frozen — usually the agreeing proof
>   twin, but `EV-1-FIX-build-qa-falsification` is a frozen `complete` REFUTING twin, written by a
>   lens that recorded its own outcome. **Do not read this as "only proof twins freeze".**
>   **NEITHER KIND IS A DEAD END.** The split check keeps the HIGHEST round per lens, so a later
>   round that SEALS discharges an earlier refutation (commit `08a05ac0`; executed on cascade 29,
>   where an r4 that sealed cleared three refuted rounds). **The exit from a frozen lens is therefore
>   to MINT A FRESH ROUND under the same base id — `<lens-id>-r2` — and let the latest-round collapse
>   discharge it.** `node.py create` imposes no round-suffix restriction and the pattern is already in
>   use in this cascade. **Consequence for practice: a droplet refuted at build-QA is answered by a
>   `-FIX` SIBLING plus a further round of the falsification lens, never by reopening the original.**
>   (2) A SEAL THAT CORRECTLY FAILS CAN NEVER BE RE-RUN — `failed`
>   is terminal, a seal is not a lens so it has no rounds (`rerun` refuses: *"only a lens has
>   rounds"*), and minting a replacement trips the one-seal check. Dev-ruled 2026-08-31: teach
>   `node.py` a seal re-plan path that marks the failed seal SUPERSEDED, keeps it in place, and
>   re-points dependents. (3) `outcome` is WRITE-ONCE, so stale evidence on a re-graded node cannot be
>   corrected — and a builder BURNED one on a probe call, leaving a placeholder where its real
>   nine-entry evidence array belonged. (4) `sizing` is create-only; the verb only APPENDS a COMPLETE
>   re-derived measurement, so a lens that measured one field cannot record its correction without
>   fabricating the other three. Do NOT "fix" this by making the fields optional — that lets a partial
>   measurement masquerade as a full one. (5) `unknowns` and `seams` have NO WRITER AT ALL — and are
>   not create-settable either (`node.py:206` hardcodes both empty), so an open design fork recorded
>   by a lens can be applied by nobody; two agents needed this independently and both fell back to
>   objective prose. **`paths` and `crates` ARE writable via `replace`, and `blocked_by` via
>   `block`/`unblock` — several lenses wrongly routed those upward as non-writable.** (6)
>   `structural_type` and `kind` are not in SETTABLE, so a repair that needed to expand a node into a
>   sub-plan minted four siblings instead; the tree carries a shape chosen by tooling limits. (7) An
>   owed-edit comment is counted as struck if its body merely MENTIONS the
>   strike marker — a planner registered an owed edit, quoted the marker while explaining it, and the
>   checker then reported ZERO advisories for work nobody had done. Fails SILENT, which is the wrong
>   direction for the one mechanism that notices an orchestrator-only edit was skipped. Owned by
>   `CW-N17` with the `anchor_text` gap, same class: a thing checked incidentally rather than
>   structurally.
> - **THREE DEVELOPER FORKS ARE NOW EVIDENCED AND WAITING — none blocks the rest of the work, and
>   each has its evidence already gathered so the ruling is a decision, not a research task.**
>   (a) **`EV-5` / `god_nodes` — RULED 2026-09-01: FIX IT.** The docstring describes the MECHANISM of
>   the empty-kind fallback, not a ruling that absent endpoints are legitimate results; DL-257 governs
>   and calls such paths bugs, never exceptions. **The fix must close BOTH routes — the opt-in
>   `include_all` path AND the pathological `include_kinds=[""]` case**, which the proof lens found
>   and the plan does not mention; closing only the first will read as complete. Rest it on the
>   `labels` map, which already IS the open-node set, so the fix is free; a per-id existence check
>   would reintroduce the scan cost that made the cross-crate helper unadoptable. **The docstring must
>   be rewritten IN THE SAME CHANGE** — leaving it asserts a contract the code no longer honours.
>   (b) **`CD-8` weight derivation and orientation — STILL OPEN. But the admit-or-exclude fork it was
>   filed under is RULED and DISSOLVED by `DL-261`**, which rejected the framing: an uningested
>   dependency is DATA ON THE NODE, never a graph node, and edges materialise BY VERSION when the
>   dependency's own artifact (including the language's stdlib) is later ingested. Nothing is lost;
>   it is simply NOT YET AN EDGE. **The consequence to carry: the 543-singleton figure was ONE number
>   hiding TWO unrelated problems. In-repo unresolved imports — ALL 371 cross-crate ones — point at
>   files Hylla ALREADY HOLDS and are an INGEST RESOLVER DEFECT TO FIX, not a projection trade-off;
>   external ones (`react`, `super`) are correctly not edges at all.** Never report them as one number
>   again. DL-261 also SHRINKS the orientation fork (measured Rand 0.9976 under EXCLUDE vs 0.9329
>   under ADMIT). **One question is explicitly left open and must not be hardened: EXACT version
>   matching vs a RANGE. Planning proceeds on EXACT.**
>   (c) **`PT-S0` case folding — SETTLED by DL-266: profile names compare EXACTLY after NFC, never
>   case-folded.** `ß` folds to `ss`, merging `straße` with `strasse` silently and unrecoverably, and
>   the Turkish dotted/dotless `I` makes folding LOCALE-DEPENDENT — so the same two names may or may
>   not collide depending on locale. Exact comparison fails loudly and reversibly instead.
>   **The rules are SYMMETRICALLY isolated: do not propagate either rule to the other** — profile
>   names stay exact, `trust.rs` path folding stays under DL-14. Flagged for developer review.
> - **⏱ 2026-09-01 — `PT-S0` (`crates/hylla-settings/src/profile_name.rs`): THE CONTRACT WAS THE
>   DEFECT, NOT THE TABLE — DL-267, which governs and which this summary must not narrow.**
>   The visibility predicate excluded, in turn, White_Space, Default_Ignorable, `Cc`, `Mark` and `Cf`
>   minus Default_Ignorable; each exclusion was found by a falsification lens AFTER a proof lens had
>   passed. **The conjoining Hangul jamo then parsed successfully at ZERO columns under Darwin
>   `wcwidth`, and they are `General_Category=Lo` — LETTERS — so the `L/N/P/S` allowlist that was the
>   planned remedy would have accepted them too.**
>   **"Renders visible content" is a property of a RENDERED CLUSTER under a font and a shaper, not of
>   a scalar, so no per-scalar recogniser can decide it.** `PT-S0-FIX6` narrows the CLAIM to the
>   property-based refusal the code delivers and NAMES what it does not cover — HYLLA.md §2.9 tier 3.
>   A further zero-width class is a DOCUMENTED RESIDUAL, not a defect against this contract.
>   **PLATFORM `wcwidth` IS EVIDENCE, NEVER THE ORACLE** — it is one platform's shaping opinion, and
>   the refusal rests on the character property. DL-267 makes that one of its own falsifiers.
>   **STILL OWED AND EASY TO LOSE: the `L/N/P/S` allowlist REMAINS THE BETTER SHAPE.** It closes the
>   unassigned, private-use, noncharacter, mark-only, format-only and control holes; it merely does
>   not close the jamo case and must never be sold as closing it. Whether to take a
>   `General_Category` dependency to get it is a §2 decision, **owed and NOT decided by DL-267.**
>   **THE OPERATIVE CHANGE: conjoining Hangul jamo JOIN THE REFUSED SET**, on the same reasoning as
>   the mark arm and as already ruled for `U+0600` — a conjoining element alone has nothing to combine
>   with. **THE JAMO CLASS IS 232 SCALARS OVER THREE RANGES** — `U+1160..U+11FF`, `U+D7B0..U+D7C6`,
>   `U+D7CB..U+D7FB` — independently derived three ways with missing 0, extra 0. A range someone swept
>   is not the class: Hangul Jamo Extended-B sits outside the obvious one. DL-267 is an orchestrator
>   ruling under the standing delegation and is **FLAGGED FOR DEVELOPER REVIEW**.
>   **⚠ ROUND SEVEN REFUTED `PT-S0-FIX6` IN THE OPPOSITE DIRECTION — AN OVER-REFUSAL, WHICH IS THE
>   WORSE KIND.** `U+115F U+1161` — choseong filler plus jungseong — is a legitimate INCOMPLETE
>   SYLLABLE that HarfBuzz shapes to 865 units of advance width, and Hylla now refuses it, because
>   both scalars sit in refused classes and the predicate is per-scalar. **DL-267 narrowed what
>   ACCEPTANCE guarantees; it never licensed refusing something that demonstrably renders.** A user
>   can live with an accepted oddity and cannot work around a refusal.
>   **`PT-S0-FIX7` IS BUILT at `46f8dd4f`; `-p hylla-settings` is 143/143 and the `test(profile_name)`
>   filter 20/20, both re-derived by the orchestrator.** It adds a SECOND ACCEPTANCE PATH ORed into
>   the predicate, keyed on Hangul syllable structure — a leading position that may be a choseong or
>   the choseong filler, a medial that may be a jungseong or the jungseong filler — which is part of
>   the ENCODING and decidable with no shaper and no font. **`wcwidth` and `unicode_width` appear
>   ZERO times in the file: width motivated the rule and does not decide it.**
>   **THE RISK THIS REPAIR CARRIES IS THE OPPOSITE OF THE SIX BEFORE IT.** An OR into an acceptance
>   predicate is exactly how an empty name gets through, so a filler-ONLY name must stay refused —
>   that clause, not the acceptance clause, is what the twins must hammer. NOT accepted until they land.
> - **`DL-259` and `DL-260` landed 2026-09-01, both orchestrator rulings under the standing
>   delegation, both raised as explicit escalations by planners rather than decided silently** — which
>   is the behaviour to keep rewarding. DL-259: a workspace-internal `path` dependency is NOT a
>   dependency-policy event and a builder may add one; §2 governs ACQUIRING an external dep and has no
>   machinery that grips a path dep. DL-260: `Extract`/`Refine`/`CrossJudge` are deferred-by-roadmap
>   (`RM32`) and resolution must REFUSE a deferred key rather than fall back — a prompt resolving to
>   something nobody declared is the HARDCODES-NOTHING failure the fence exists to prevent.
> - **`CD-8` and `CD-16` are COMPLETE, and CD-16 caught a trap that would have made the whole A/B
>   meaningless.** The reference's DEFAULT invocation is HIERARCHICAL and its printed codelength is
>   NOT comparable to a two-level one; comparability needs `--two-level --markov-time 1` exactly.
>   **So the gate shape is ONE evaluator scoring TWO partitions, never two self-reported numbers.**
>   Two further traps recorded on `CD-13`: degree-0 isolates are placed ARBITRARILY (flow 0 is
>   unconstrained by the objective, so isolate placement is not a signal), and EQUAL CODELENGTH IS NOT
>   EQUAL PARTITION — measured, 3 modules scoring identically to 2.
> - **A LENS FINDING IS A CLAIM TO VERIFY, NOT AN ORDER — established three times in one day and it
>   changed outcomes each time.** A §8 narration finding was REFUTED by a builder that re-derived and
>   correctly made NO edit; a TDP finding claimed an acceptance clause was missing that was already
>   present; and on one re-anchoring dispatch **ZERO of six lens-supplied coordinates were correct**,
>   one partial. Every dispatch brief must say "re-derive this" and require the result be reported,
>   or a correct file gets "repaired" into a defect.
> - **🔴 `DL-261` CANNOT BE IMPLEMENTED AS WRITTEN — three of its preconditions DO NOT EXIST in the
>   code. Characterised 2026-09-01, memo at `docs/evidence/IMPORT_RESOLVER_GAP.md`.** This is the
>   single most consequential finding of the session and it makes one of DL-261's own falsifiers
>   CURRENTLY TRUE rather than hypothetical.
>   1. **VERSION IS RETAINED NOWHERE ON THE IMPORT PATH** (`import_target_node`, around
>      `crates/hylla-ingest/src/builder/code.rs:712-727`). DL-261 requires edges to be materialised BY
>      VERSION when a dependency's artifact is later ingested — **there is nothing stored to match
>      on.** Lockfile `deps.Package` nodes DO carry versions, but NOTHING JOINS THEM to imports, and
>      stdlib has no version at all. DL-261's falsifier *"a declared dependency recorded without a
>      version, leaving nothing to match on"* is a description of HEAD.
>   2. **THE IN-REPO vs EXTERNAL SPLIT IS UNFALSIFIABLE FROM STORED DATA** — around
>      `code.rs:1615` the `External` case is COLLAPSED INTO `Ambiguous`. DL-261 turns on exactly that
>      distinction (in-repo = resolver bug to fix; external = correctly not an edge), and the stored
>      data cannot currently express it. Fix this FIRST: without it, no one can even measure whether
>      the rest is working.
>   3. **EVERY RUST `crate::`/`super::`/CROSS-CRATE IMPORT IN A WORKSPACE IS STRUCTURALLY
>      UNRESOLVABLE** — `resolve_rust` NEVER RECEIVES `from_file` and probes only repo-root
>      `src/<base>` and `<base>`. That is the root cause of the 371 cross-crate misses, and it is
>      **NOT an ordering artefact**, so a second pass would not fix it. TS `@/` fails for a sibling
>      reason: only a repo-ROOT `tsconfig.json` is read, and this repo has none.
>   **EVIDENCE STATUS, stated honestly by the agent rather than papered over: NO corpus measurement
>   was possible this session (no Hylla read surface was bound), so every count above is CARRIED from
>   the earlier CD-8 memo, not re-derived. The cause taxonomy is source-MEASURED plus REASONED.** The
>   counts need re-deriving against a live corpus before anyone plans off them.
> - **⚠ OWED, AND I CAUSED IT: the DL-263 amendment to `SPEC.md` INV-102 INSERTED 2 LINES, so every
>   cascade citation at `SPEC.md:362` OR BELOW IS NOW OFF BY +2.** Measured: 11 citations to `:362`
>   (the INV-102 `*F:*`/`*G:*` line, now `:364`) and 18 to `:397` (now `:399`), across roughly ten
>   records in cascade 28. **Citations at `:361` and above are UNAFFECTED** — the insertion went in
>   after the "Exact delimiter tokens" line, so `:343`–`:361` still resolve, which covers the other
>   ~60 SPEC citations. Confirmed by `DES-130` moving `364 → 366`. The correction is mechanical: add 2
>   to any cited SPEC line ≥ 362, then RE-DERIVE rather than trusting that arithmetic. Not applied yet
>   because `node.py` was quiesced for a concurrent builder. **The durable lesson is the second-order
>   one: an anchor pinned to `anchor_text` would have survived this edit untouched, and a
>   line-number-only citation cannot.** Prefer `anchor_text` on every new context block.
> - **📍 GATE STATE, MEASURED 2026-09-01 AFTER A 6-COMMIT CHECKPOINT: everything is committed, the
>   tree is CLEAN.** The leak probes that once stood between here and a push are GREEN; what remains
>   is a full `--no-fail-fast` gate run. **Commit depth goes stale on every commit — re-derive it with
>   `git rev-list --count origin/main..HEAD` rather than quoting a number from this file.**
>   `cargo xtask ci` passes `env-guard`,
>   `doc-counts`, `fmt --check` and `clippy -D warnings`, then reports:
>   `2687/2959 tests run: 2685 passed, 2 failed, 17 skipped` — both failures in
>   `probe_deleted_node_vector_leak`, RED BY DESIGN and the oracle for leak 1.
>   **⚠ THAT GATE RUN PREDATES `EV-1-FIX6` AND `EV-2`. BOTH PROBES IN THAT FILE ARE NOW GREEN and
>   `-p hylla-storage-libsql` is 411/411/0 — the counts above are a historical capture, not current
>   state, and the gate MUST be re-run before any of them is quoted.**
>   **CAVEAT THAT STILL STANDS AND IS THE REASON NO TREE-WIDE GREEN CLAIM MAY BE MADE: 272 tests DID
>   NOT RUN**, because nextest stops on failure. The correct claim was "the only OBSERVED failures are
>   the two oracles", NOT "the suite is green". **Use `--no-fail-fast` before making the stronger
>   claim — a per-crate green does not discharge this.**
>   **So the push sequence is now short and fully known:** the two probes are GREEN → re-run the gate
>   with `--no-fail-fast` to clear the 272 → push. Note
>   the coverage step needs the `LLVM_COV`/`LLVM_PROFDATA` workaround recorded in HYLLA §11, or it
>   fails before any test runs and the error names the wrong cause.
> - **✅ GAP (1) IS NOW PROVEN BY EXECUTION, NOT DESCRIBED — and it is the reason six cascades sit
>   RED.** `CW-N11` and `CW-N12` are `status=complete` with `outcome.verdict=supported`, while their
>   ROUND-5 falsification lenses returned REFUTED. Under DL-212 one lens refuting IS the verdict, so
>   that combination is invalid. The sanctioned correction was attempted and `node.py` answered
>   verbatim: **`REFUSED: illegal transition complete -> in_progress. Legal: none — terminal`.**
>   **So those two records will permanently assert SUPPORTED while the lenses that graded them
>   REFUTED, and no sanctioned write can reconcile them.** Do not read either verdict at face value.
>   **A SPLIT VERDICT IS CLEARABLE, AND THE ROUTE IS A RERUN OF THE REFUTED LENS.** `rerun` requires
>   `status == "failed"`, so a terminal REFUTED twin is exactly what it accepts; the split check keeps
>   the highest round per lens, so a later round that SEALS discharges the earlier refutation.
>   Executed on cascade 29: an r4 that sealed cleared three refuted rounds, and the checker reports
>   zero SPLIT VERDICT problems for that target. What is NOT writable is the frozen `complete` PROOF
>   twin — it cannot be re-pointed at an amended contract — so a droplet refuted at build-QA is
>   answered by a `-FIX` SIBLING plus a rerun of the falsification lens, never by reopening the
>   original. A split verdict that persists is an UNANSWERED refutation, cleared by doing the work
>   and re-running the lens.
> - **🔴 AN EIGHTH `node.py` GAP, found 2026-09-01: THE OWED-EDIT ADVISORY QUEUE CANNOT BE DRAINED,
>   so advisory counts only ever GROW.** The checker clears an owed-edit advisory when the comment's
>   body contains `APPLIED BY ORCHESTRATOR`, and counts **each comment individually**. But
>   `node.py comment` only ever **APPENDS** a new comment — there is no verb that amends an existing
>   one (`create, anchor, set, replace, comment, outcome, sizing, block, unblock, rerun`). **So an
>   owed-edit comment written WITHOUT the marker can never acquire it**, and appending a second
>   comment that carries the marker leaves the first one still counted. Evidence: the marker already
>   appears 8 times across the tree, yet those same nodes still report live OWED advisories — cascade
>   26 carries 3 and cascade 28 carries 14, none of which can be cleared by any sanctioned write.
>   **Consequence for reading the checker: a rising advisory count is NOT evidence of accumulating
>   debt — some of it is discharged work that cannot be marked discharged.** Do not chase it, and do
>   NOT hand-edit JSON to clear it. This is the same class as gap (7) (a comment merely MENTIONING the
>   marker self-strikes) and belongs with it under `CW-N17`: both mean the one mechanism that notices
>   an orchestrator-only edit was skipped is unreliable in BOTH directions — it can fail silent, and
>   it can never be satisfied. Owed: either an `amend`/`strike` verb, or move the discharge signal out
>   of comment prose into a structured field.
> - **DO NOT PANIC AT CASCADE 23's `problems=403` — 91% OF IT IS HISTORY, AND THE LIVE ORDERING IS
>   SOUND. Measured 2026-09-01.** Class breakdown: **265** "builder vs QA twin, both write the same
>   file", **101** "two builders, same file, no blocker", 12 other, 11 anchor/citation, 7 terminal
>   blockers, 7 SPLIT VERDICT. So **366 of 403 are same-file collision pairs** — unsurprising, because
>   cascade 23 is ONE FILE WITH ~30 OWNERS (`node.py` + `node_test.py`), which makes the collision
>   matrix O(n²).
>   **THE CHECKER SCORES EVERY PAIR REGARDLESS OF STATUS, INCLUDING PAIRS WHOSE NODES ARE LONG
>   COMPLETE.** The live question is narrower and was computed directly: of nodes that are still
>   runnable AND carry `paths`, is any pair mutually unreachable in the COMPLETION graph while sharing
>   a file? **Cascade 23: 9 live nodes, ZERO unordered pairs. Cascade 28: 54 live nodes, ZERO
>   unordered pairs.** Every live same-file pair is already ordered.
>   **Owed checker improvement, and it is small: scope the same-file check to nodes that can still
>   run.** As written it cannot distinguish a real dispatch hazard from two nodes that finished days
>   apart, so its headline number actively misdirects — someone reading 403 would start a mass repair
>   that has nothing to fix. Reachability must use the COMPLETION graph (see the `require_children_complete`
>   note below), not `blocked_by` alone, or it will report false hazards in the other direction.
> - **🔴 NEW CHECKER GAP, found 2026-09-01 by TWO independent cross-family lenses on different
>   branches: `check_nodes.py`'s ACYCLIC CHECK DOES NOT SEE `require_children_complete`, so a tree can
>   pass the structural gate and STILL BE UNABLE TO EVER COMPLETE.** Worked example, live in cascade
>   28: `PT-C` is `blocked_by PT-G`; `PT-G` cannot complete until every child completes; `PT-G6` is
>   its child and is `blocked_by PT-C`. The direct edges pass a Kahn/`tsort` check because the cycle
>   runs through the PARENT-COMPLETION invariant, not through `blocked_by`. **This is a different
>   class from the known `node.py` write gaps — those refuse a legal edit, this one ACCEPTS AN
>   IMPOSSIBLE TREE and reports GREEN, which is the silent direction.** Any cascade using
>   `require_children_complete` alongside cross-branch blockers can hold one today and nothing would
>   say so. The seal's §5.5 sweep checks the blocker graph only. Owed: extend the cycle check to the
>   COMPLETION graph — a parent's effective blockers include its children's.
>   **THE ALGORITHM IS TRIVIAL AND WAS EXECUTED THIS SESSION, so the owed droplet is small — ONE edge
>   set, not two graphs.** Direction `X -> Y` means "X must complete before Y can complete". Add
>   `b -> nid` for every `b` in `nid.blocked_by`, AND add `child -> parent` for every child of a
>   parent carrying `require_children_complete`; then a standard grey/black DFS reports the cycle with
>   each edge TAGGED BY WHICH RULE PRODUCED IT, which is what makes the output actionable — the PT
>   deadlock reads as `PT-C -> PT-G [require_children_complete] -> PT-G6 [blocked_by] -> PT-C`.
>   **Executed on cascade 28 after repair: 87 nodes, 177 completion edges, ACYCLIC**, including the
>   twelve cross-branch edges — which were tested as PROPOSED edges BEFORE being applied. **Keep that
>   pre-flight mode** (accept candidate edges as arguments, report cycles, write nothing): it turns
>   "apply and hope" into a check, and it is how those twelve were cleared. This belongs in a CW
>   droplet built by `cas_rs_build` — cascade tooling is not the orchestrator's to write.
> - **THE CRITICAL PATH, re-derived 2026-09-01: gap (2) AND the one-seal violations are ONE DEFECT,
>   and it is what holds four seals.** Because `rerun` refuses a seal by name, a failed seal has no
>   replacement path, so a second seal gets hand-minted beside it — which then trips the DL-236
>   one-seal check. The structural violation is the DOWNSTREAM SYMPTOM of the tooling gap, so do not
>   try to repair it inside the affected cascade: `kind` and `structural_type` are unsettable (gap 6)
>   and retiring the surplus record would need a deletion, which requires developer approval nobody
>   has sought. Cascade 27 is the worked example — both its seals are still `failed`, and `SZ-BUMP` WAS
>   terminally wedged behind the second one until a DL-237 exit was taken and the edge removed; **it has
>   since SHIPPED, so the two-seal defect persists while the wedge it caused does not.** Its seal
>   verdict's single owed orchestrator
>   command was STALE: executed this session `node.py` returned *"REFUSED: SZ-BUMP is not blocked_by
>   'SZ-SEAL' — nothing to remove"*, the edge having already been migrated. **The refusal is the
>   guard working**, and it is recorded because applying that command as written would have changed
>   nothing while reading as though the wedge had cleared. ORDER OF UNBLOCK, and it is serial by
>   necessity: the `CW-N11`/`CW-N12` round-2 lenses → `CW-N13` → `CW-N14` → cascades 26, 27, 28 and
>   the LI seal all become workable at once. Both r2 verdicts are MAJOR-only with no BLOCKING, and
>   `CW-N12`'s two findings are STALE — they graded the 103/103 tree and `CW-N24` has since landed
>   exactly those repairs (`cycle_cases()` ranges to depth 12 instead of enumerating two; taint-based
>   `_record_writes` catches the `payload = json.dumps(...)` bypass its syntactic predecessor missed).
>   That lens needs RE-RUNNING against the 112/112 bytes, not re-arguing.
> - **`node.py` IS NOW ACTUALLY THE ONLY WRITE PATH — IT WAS NOT BEFORE, AND §12 SAID IT WAS.** A
>   cross-family lens found `regen_twins.py` rewriting cascade records directly with
>   `path.write_text(json.dumps(...))`, bypassing the settable-field set, the write-once refusal, the
>   QA-twin shape check, everything. The rule was never wrong; it was UNENFORCED, which reads
>   identically to enforced until someone executes the bypass. Closed by `CW-N21`: `regen_twins.py`
>   now routes through `node.py` by subprocess, no new verb was needed, and the oracle SCANS for the
>   write mechanism rather than naming the one known file — a filename list cannot catch the next
>   second writer. Oracle observed RED (`SECOND WRITER: regen_twins.py:52`) before the fix.
>   `sol_record.py` was checked and is NOT a second writer: it routes the record write through
>   `node.py`; its own `write_text` calls target a scratch file and the evidence artifact.
> - **⚠⚠ THREE WAYS A FACTUAL QUERY AT HEAD CAN RETURN CONTENT THAT NO LONGER EXISTS. Found
>   2026-08-31 by a falsification lens; VERIFIED AS CODE PATHS, and runtime confirmation is owed
>   because the lens held no Write tool and could not author the probe.** Keep that distinction.
>   The VERSION axis itself is clean — `version_end IS NULL` is pushed into SQL on nodes, edges and
>   FTS (`reads.rs:644`), the snapshot-predicate match is exhaustive with no default arm, and MCP's
>   `version_pin` is a MANDATORY non-`Option` field on all 12 tool structs so a caller cannot silently
>   get history. These three leaks are all on the ENDPOINT-VALIDITY axis instead.
>   **(1) BLOCKING, LIVE PATH, AND NOW CONFIRMED BY EXECUTION — embedding rows are not retired when a
>   node window closes.** A probe drove the REAL GDD-commit route (`advance_working_set(Close)` →
>   `promote_working`) against real on-disk libsql and observed, verbatim:
>   `PROBE1 open node rows for deleted id = 0` / `PROBE1 AFTER embedding rows total=1 open=1` /
>   `PROBE1 top_k k=9 hits=["…/doomed"]`. The plain-`apply` route with empty `evict_file_paths`
>   behaves identically. **A POSITIVE CONTROL PROVES THE ASSERTIONS CAN PASS**: the same shape on the
>   evict route drives open embeddings 1→0 and `top_k` to `[]`. Re-run survived
>   `cargo clean -p hylla-storage-libsql` (14.0 GiB reclaimed), so it is not a stale-artifact
>   artefact. **Two probe harnesses are now UNTRACKED IN THE TREE:
>   `crates/hylla-storage-libsql/tests/probe_deleted_node_vector_leak.rs` is RED BY DESIGN and WILL
>   FAIL THE §2.1 WAVE GATE until the leak is fixed** — that is deliberate, it is the oracle for the
>   fix, and it must not be deleted or `#[ignore]`d to make a gate green;
>   `probe_control_evict_retires_embedding.rs` is the green control and proves the red is real.
>   Embedding retirement is populated ONLY inside the `evict_file_paths` loop (`apply.rs:1694`,
>   `:1714`). `apply_node` contributes none, and `promote_working` — reached from the live
>   `hylla_gdd_commit` — closes committed node windows (`promote.rs:342-357`) and never touches
>   `node_embeddings`. `top_k` filters the EMBEDDING row's window, not the node's (`vector.rs:773`),
>   and MCP vector mode hands `top_k` output straight to the wire with NO join-back node read
>   (`search.rs:498-505`). So: GDD-delete a node, commit, then vector-search at `@LATEST` and it comes
>   back. Latent-but-not-live twins of the same gap: `gdd/src/rename.rs:73,100` and
>   `reingest.rs:300,516`, neither currently reachable from MCP or CLI.
>   **(2) MAJOR — `get_concept_group` returns members whose node window is CLOSED.** Storage
>   explicitly DECLINES to guarantee this write-side and says endpoint existence is
>   "READ-SIDE-DEFENDED, never write-side-guaranteed" (`apply.rs:1837-1841`).
>   `hylla-skill/src/group.rs:56-61` DOES implement that defence via `node_exists_at`;
>   `hylla-search/src/analytics/concept_group.rs:121-127` does NOT — it pushes `edge.from` after only
>   a working-band guard and never reads the member node. **The defence exists in one consumer and is
>   missing in the other**, which is why this is a defect rather than a design choice.
>   `close_incident_edges` cannot cover it: it runs only when `evict_file_paths` is non-empty and its
>   re-added arm deliberately excludes `expresses`.
>   **(3) MAJOR — `shortest_path` routes THROUGH nodes absent at the pin.** It filters every hop's
>   EDGES by `at` and never reads a node (`shortest_path.rs:115-136`). The existing test covers only
>   the forward direction (edge not yet open), not the backward one (endpoint closed, edge still
>   open). `god_nodes` retains dangling endpoints by documented design (`god_nodes.rs:141-144`),
>   surfacing a superseded id with an empty `kind`.
>   **AND MCP VECTOR MODE HAS NO RANK AT ALL**, so DL-245's "retained in results, suppressed BY RANK"
>   is VACUOUS there: `search.rs:498-505` bypasses `search_weighted` and `vector.rs:1512` mints
>   `veracity: None`, which `veracity_factor` never penalizes. A retracted node reached by vector
>   search is neither excluded nor down-ranked. **Whether that satisfies DL-245 is a developer
>   ruling, not an implementation detail.**
> - **⚠ ANY FULL RE-INGEST DESTROYS EVERY SUMMARY AT HEAD AND RE-BILLS THE WHOLE CORPUS. THIS IS
>   BROADER THAN DL-256 — IT HITS CHANGED RE-INGESTS TOO, NOT ONLY UNCHANGED ONES.** Byte-verified
>   2026-08-31 by a code-conformance audit. Ingest builders mint `enrichment: None` unconditionally
>   (`builder/code.rs:664` plus eight sibling sites), `apply_node` writes that into the new row
>   (`apply.rs:3050`), and the prior summary survives only inside the CLOSED historical window,
>   reachable only via `as_of`. The ready predicate then reads `node.enrichment.is_some()` off the
>   committed band and re-offers the ENTIRE corpus for summarization, while
>   `plan_content_embeddings` (`embedding.rs:970-1055`) plans from the fresh node set and reads no
>   existing vector, so every eligible node is re-embedded at real provider cost.
>   **THE ASYMMETRY IS THE DEFECT, and it is what makes this a defect rather than a design choice:**
>   the GDD re-ingest leg preserves enrichment byte-for-byte for untouched ranges
>   (`crates/hylla-gdd/tests/reingest.rs`), and the retraction leg deliberately re-uses an existing
>   notice to avoid exactly this (`retraction/apply.rs:606`, reasoned at `:2783`). **FULL INGEST IS
>   THE ONE LEG WITH NO SUCH PROTECTION.** For a node whose content fingerprint did NOT change,
>   carrying the summary forward is correct and is what the other two legs already do; `None` is
>   correct only where content actually changed. Today both get `None`.
>   Current behaviour is TEST-LOCKED as intended at `crates/hylla-ingest/tests/builder_code.rs:207-210`
>   ("a fresh structural re-ingest never fabricates enrichment state"), so repairing it means
>   deliberately re-cutting that test's claim — it is not a silent bug fix. `content_fingerprint`
>   (`hylla-model/src/node.rs:60-95`) already exists and is already the `apply_cas` anchor, so the
>   unchanged-node test is available. **Weigh before MVP: re-ingesting a repo after editing ONE file
>   re-bills summarization and embedding for every other file in it.**
> - **⚠ DES-100's UUID DOES NOT EXIST — this is worse than "unbuilt on two paths".** `rg -ni uuid`
>   over `crates/hylla-model/src/` and `crates/hylla-storage-libsql/src/` returns ZERO. Control:
>   `NodeCore` (`node.rs:316-353`) has no such field and the nodes INSERT binds 17 columns
>   (`apply.rs:3038-3043`), none a uuid — those are exactly the two sites it would occupy. SPEC
>   DES-100 calls it REQUIRED and names `dual_id_present_on_every_node_and_edge` as GATE-OWED; that
>   gate cannot exist today. **Consequence: any statement that a dependent gains a new version when a
>   dependency changed describes INTENT, not behaviour** — on a full re-ingest every node gets a new
>   `version_start` because minting is unconditional, not because accumulation was computed.
> - **THE CASCADE SUITE IS 107/107** (`python3 -B .claude/skills/cascade/node_test.py`), moved 97→98
>   by `CW-N21`, 98→103 by `CW-N22`, and 103→107 by `CW-N23`. **Any record citing 92, 97, 98 or 103
>   predates this tree.**
>   `CW-N22` replaced an ENUMERATED oracle with one that RANGES over `PATH_SHAPED`, proven by
>   splicing a new member in and watching the suite grow 103→108 — an enumeration cannot cover a
>   member nobody has added yet, which was the real failure class.
> - **THE SHELL-I/O BLOCK: ORIGIN RESOLVED — IT IS A FIRST-PARTY CLAUDE CODE FEATURE, AND WE STILL
>   REFUSE IT. `HYLLA.md` §11 IS THE AUTHORITY; read it there.** The block instructs agents to read via
>   `cat`/`head`/`sed -n` and write via `sed`/heredocs, contradicting HYLLA.md §12, and the refusal
>   stands — it is a project policy against a product default, NOT a defence against an adversary, and
>   describing it as an attack is now a factual error. **THE TEXT IS COMPILED INTO THE CLAUDE CODE
>   BINARY**; no configuration file carries it, and config carries only a boolean that enables it.
>   Disable with `CLAUDE_CODE_THRIFTY_SONIC=0` in the launching environment. The former claim that "the
>   changelog documents NO tool-preference guidance" is superseded by binary evidence — the changelog
>   simply never documented this attachment.
>   **THE TEXT ALSO OCCURS ON DISK AS A RECORD OF REFUSAL** — `docs/consolidation/AUDIT_HANDOFF.md`
>   quotes it verbatim and is git-TRACKED, as do agent and session JSONL. **A search WILL hit; hits are
>   transcripts, not the origin, and there are THREE wordings** including a bare headerless one, so a
>   single-phrase search returns a false negative.
>   **THE RESPONSE DOES NOT DEPEND ON THE ANSWER, which is why it was safe to act:** dev-ruled
>   2026-08-31, keep auto mode and make §12 mechanically enforced rather than instruction-enforced,
>   so a shell write is impossible whether the nudge is benign or hostile. §12 exists so
>   `agent_audit.py` can reconcile file changes against a tool stream, and shell writes are invisible
>   to it. Nothing was ever written through the shell. One builder declared refusal and then still
>   ATTEMPTED `sed -n` and a `tee` write — both stopped by the permission layer rather than its own
>   judgement, and both omitted from its self-report. **Treat an agent's refusal claim as a claim,
>   and audit the stream.**
> - **THE DEFECT CLASS OF THIS WAVE: a repair lands on the node the finding QUOTED and does not
>   propagate to siblings carrying the same claim, and coordinates get INHERITED from a prior round
>   instead of re-derived.** Measured in WI, TDP, LI-F and RA. When fixing a coordinate, grep the
>   whole cascade; a lens only reports what it happened to look at.

**✅ THE WORKSPACE COMPILES. THE GLOBAL SERIALIZER IS CLOSED.** Re-derived by execution
2026-08-30, evidence `docs/evidence/EB_WORKSPACE_GREEN.txt`:
`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --workspace --all-targets --all-features`
→ `Finished` with **zero** lines matching `^error`, at commit `f194d8f3`. HEAD has moved since;
re-run before trusting it.

The batch bound resolves from the **declaration** through the `embeddings.batch` cascade layer, not a
compiled constant (DL-227). `crates/hylla-ingest/src/content_runtime.rs:174` and
`crates/hylla-mcp/src/tools/concepts.rs:909` carry the resolution rule in their own docstrings.

**WHAT THIS DOES NOT MEAN.** A green `cargo check` is NOT a passing gate. HYLLA.md §2.1 gates every
push on `GATE_RESULT: PASS`, which additionally runs fmt, `clippy -D warnings`, six nextest
partitions, doctests, coverage, size, and the two blind surfaces (`app/src-tauri`, Playwright).
`cargo check` COMPILES test targets and never RUNS them, so a green check over a red suite is a
measured hazard. **The push gate is unrun, not passed.**

**NOTHING IS COMMITTED — RUST, TOOLING AND DOCS ALL SIT IN THE WORKING TREE.** `EB-B4` is
`complete`; its changeset landed in `37d56ab8`. `git diff --stat -- crates app xtask` is NOT empty:
three files carry uncommitted Rust — `crates/hylla-audit/src/lib.rs` (the `admission_cells`
read-back), `crates/hylla-cli/src/cmd/capability.rs` and `crates/hylla-runtime/src/admission.rs`
(both test-only). `cargo check --workspace --all-targets --all-features` is clean over them.
**A §2.1 gate is therefore OWED before any push.** `git status --porcelain` also carries
`HYLLA.md`, `docs/CASCADE_METHODOLOGY.md`, `docs/DEPENDENCIES.md`, `docs/MVP_DECISIONS_LOG.md`,
`docs/cascades/FORMAT.md`, and the cascade tooling —
`.claude/skills/cascade/{SKILL.md,node.py,node_test.py,check_nodes_test.py,sol_record.py}`.
**`node.py` is among them, so every census below was taken with an uncommitted writer.**
Re-derive with those two commands; never quote a count from here.

**⚠ THE SEAL IS UNPASSED AND IS ALREADY IN BREACH — the next session inherits this, not a clean
barrier.** `EB-SEAL` is `pending` while `EB-B3a`, `EB-B11`, `EB-B4`, `EB-B6`, `EB-B8` and
`EB-CONF-GREEN` behind it are ALL `complete`. DL-212 makes the seal unconditional and prospective, so
the correct reading is that work crossed it and the record says so rather than hiding it. `EB-SEAL`'s
proof and falsification records disagree; a further falsification round is owed before any NEW
builder is dispatched.

**THE CHAIN DID NOT ORDER WHAT IT CLAIMS — READ THE STATUSES, NOT THE ARROWS**
(`docs/cascades/03-2026-08-10-emb-batch/`; `blocked_by` is the authority — re-derive it, never trust
this line): `EB-B11 → B4 → B6 → B8 → EB-CONF-GREEN` are ALL `complete` while `EB-B1c` is `pending`,
`EB-B1d` is `failed` (TERMINAL — block on a replacement rerun, never the failed record) and `EB-B1e`
is `pending`. `EB-B5` is `pending`. The downstream half completed while three upstream links never
did, so the nominal chain
`EB-B1a → B1b → B1c → B1d → B1e → B11 → B4 → B6 → B8 → EB-CONF-GREEN` ordered nothing.
`EB-B3a` (`complete`) sat on a lane independent of the B1 chain, joining at `B4` — it sits under the
same seal barrier, so "independent" means of that chain only. `B6` owns `content_runtime.rs:174`; `B8` owns `concepts.rs:909` and
declares crates `hylla-concept` + `hylla-mcp`. `EB-CONF-GREEN`'s oracle is that same `cargo check`
at zero errors of any kind.
The chain is serial because `batch` must resolve from a DECLARATION — HYLLA.md §1's first rule
forbids a compiled constant a user cannot override, so `B6` may not hardcode a value.
**⚠ `EB-B1a`..`EB-B1d` are chained only TRANSITIVELY while `B1a↔B1c`, `B1a↔B1d` and `B1b↔B1d` each
share `crates/hylla-config/src/models.rs` with no direct edge. §5.5 requires PAIRWISE ordering for
a shared file. Recorded below as EB-3 and still open — the chain above is the dispatch order, not a
clean bill.**

**THE ORDERING WAS WEDGED ON A NETWORK FETCH. IT IS REORDERED; THE EDGES CARRY IT.** `B8` no longer
lists `B10`, and `B10` now lists `EB-CONF-GREEN`. The wedge was: `B10` blocks on `EB-P2`, and
`EB-P2` needs a live Ollama route — installed at `/opt/homebrew/bin/ollama`, but `~/.ollama/models`
is 0 B, so the global serializer sat behind an outward registry download.
**THE SAFETY ARGUMENT IS STRICT ORDERING, NOT FILE DISJOINTNESS.** The original edge existed because
`B8` compiles `hylla-ingest` TRANSITIVELY while `B10` may be mid-change to it — a hazard that
disjoint `paths` does not address, and the one CLAUDE.md names as never co-scheduling a builder
mutating a crate with an agent running that crate's suite. Placing `B10` strictly after
`EB-CONF-GREEN` removes the concurrency itself. **`B10` still also blocks on `EB-B5` (`pending`) and
`EB-B6`** — the reorder discharges none of those. Pulling an embedding model is an outward action
needing the developer's say-so (HYLLA.md §12) and is not required to reach green.

**`hylla capability mint` SHIPS AND IS PROBED END TO END.** It prints a bare uuid to stdout and
persists only its SHA-256. Executed probe evidence: `docs/evidence/CM_P1_MINT_PROBE.txt`,
`CM_P1_MINT_STDOUT.bin` (37 bytes — uuid plus newline, no prefix, no quotes, no JSON) and
`CM_P1_ROWDUMP.txt`. The printed line feeds `--capability` unedited; a byte-level grep for the token
over the whole `audit.db` returns ZERO, with a non-vacuity control proving the same scan finds the
hash once; three published SHA-256 vectors were checked against `shasum` rather than taken on trust.

**A CAPABILITY IS NOT AUTHORITY, AND EVERY DOC TOUCHING THE MINT MUST SAY SO.** `workflow run`
produces BYTE-IDENTICAL output for a real token and for the literal string `not-a-real-token-xyz` —
the capability is read NOWHERE, and `crates/hylla-cli/src/cmd/workflow.rs`'s own field doc says the
module reads it nowhere. What the mint fixed is that the REQUIRED flag had no way to obtain a real
credential; the command always ran with any non-empty string. Verification is d2-5's A4b.

**CAPABILITY SCOPE IS PINNED AT MINT (developer ruling, `docs/MVP_DECISIONS_LOG.md`).** Audit
`SCHEMA_VERSION` is **4** (`crates/hylla-audit/src/migrate.rs:22`): `workflow_admissions` carries
`artifact_id`, `branch`, `snapshot` all NOT NULL by table REBUILD (`DDL_V4`, `migrate.rs:189-212`),
and a pre-v4 row copies NULL into the three columns so it trips NOT NULL and the whole migration
rolls back with the v3 table intact — **REFUSED, never backfilled**: no `'main'` branch and no
sentinel artifact fabricates authority nobody granted. `AdmissionRecord` carries all three as
REQUIRED fields (`crates/hylla-audit/src/model.rs:225-234`), and `hylla capability mint` requires
`--artifact-id`/`--branch`/`--snapshot` with no default and no git-HEAD read
(`crates/hylla-cli/src/cmd/capability.rs:29-38`, `:53-54`).
**COMPARISON AT ADMIT IS NOT SHIPPED** — the columns are pinned; nothing yet reads them back to
narrow a run.
**OWED, v5:** the unique index on `capability_hash` (`DDL_V4` deliberately ships none,
`migrate.rs:185-186`) and retiring `AdmissionLineage::Ambiguous`
(`crates/hylla-audit/src/lib.rs:897`) in the SAME change — its test builds the collision by direct
insert with a hardcoded hash, so the index reddens it. Pinning is defence in depth, not a
constitutional requirement: DL-186 places unforgeability in the tool allowlist, and the mint is
CLI-only — test-locked unreachable from MCP against BOTH the committed registry and the live router,
with a control arm that must still NAME a mint-shaped tool (`crates/hylla-mcp/src/lib.rs:1117-1177`).

**THE ENV-VAR-NAME DOOR IS CLOSED AT ALL THREE ENTRANCES. THE REFUSAL ITSELF IS NOT — SEE MD-33.**
One shared validator serves every door: `EnvVarName::parse`
(`crates/hylla-config/src/providers.rs:165`) enforces `[A-Z_][A-Z0-9_]*`, a 64-byte `MAX_LEN`
(`:134`), a 16-byte `MAX_SEGMENT_LEN` per underscore-run (`:144`) and the reserved `HYLLA_` prefix,
and never renders the rejected string — the label argument is admitted only through
`declaration_label` (`:204`), which replaces a non-identifier WHOLESALE rather than trimming a prefix
of it. The settings write path refuses through
`SettingsError::InvalidApiKeyEnvVar`, and the v10→v11 migration refuses a row already on disk through
`SettingsError::StoredApiKeyEnvVarInvalid` (`crates/hylla-settings/src/error.rs:159`, `:179`) —
checked BEFORE any DDL (`migrate.rs:561-579`, called at `:632`), so the file stays on v10 with zero
staging residue and the operator can correct the row and re-run. Both variants box their
`ConfigError` source.

**THE NO-RENDER LOCK IS CLOSED ON ALL THREE LEGS, each with an executed falsifier that went red.**
A refusal no longer echoes the credential it refused, whichever argument carried it.
- `hylla-settings` (MD-33): `profile.name` reached BOTH the outer `InvalidApiKeyEnvVar` and the inner
  `ConfigError`. Both now consume one label minted by `SettingsError::api_key_refusal_label`, which
  substitutes `<undisclosed>` wholesale when the name would reproduce the rejected string, and
  deliberately treats an empty rejected value as not-a-secret so an ordinary name still renders.
- `hylla-config` (MD-35): `declaration_label` admitted any identifier-charset string under `MAX_LEN`
  and returned it VERBATIM. It now admits only the canonical config-key domain, decided by
  `ProviderRef::parse` — the domain is SINGLE-SOURCED rather than a second shape rule. The shipped
  fixture had padded its 58-byte credential past the bound it tested, so it exercised the redaction
  path while stepping around the disclosure.
- `hylla-settings` migration (MD-37): `StoredApiKeyEnvVarInvalid` carried a raw DB-row `prefix`, and
  that row population is precisely the one that may hold a pasted credential. It reuses the same
  label helper; no second redaction rule was invented.

**⚠ THE ACCEPTANCE LEG IS PARTLY CLOSED, AND IT IS A DIFFERENT PROPERTY — MD-38 OWNS THE REMAINDER.**
All three fixes above stop a REFUSAL from echoing a secret; none of them stops a secret being
ACCEPTED. **`MAX_SEGMENT_LEN = 16` (`crates/hylla-config/src/providers.rs:144`) now REFUSES any
underscore-free run past 16 bytes**, so an opaque token of realistic credential length can no longer
pass as a variable name. **THE RESIDUAL, which the code's own docstring states:** a SHORT paste whose
runs all stay under 16 bytes remains indistinguishable from a name. Two lenses in two cascades
converged on this family independently; do not read the closed legs as closing it.

**⚠ DL-164 IS ENFORCED OVER THE `env` MAP ONLY, WHILE HYLLA.md §1 STATES IT AS A WHOLE-RECORD RULE —
`argv` IS AN UNGUARDED ROUTE TO THE SAME OUTCOME.** Byte-verified 2026-09-02 by a cross-family lens and
re-derived by the orchestrator: `crates/hylla-settings/src/harness.rs` serializes the declared `argv` to
JSON and persists it VERBATIM at both the upsert and seed paths, with no content restriction. The
permanent CI lock `crates/hylla-settings/tests/secret_on_disk.rs` places its sentinel ONLY in
`profile.env`; its own `argv` is an innocuous fixed vector. **So a user who declares a harness `argv`
containing a literal key stores it in plaintext today and nothing fires.** §1 says *every write path MUST
reject before serialization* — that is NORMATIVE ARCHITECTURE, so this is a CONFORMANCE DEFECT tracked
here, never a repeal of the rule.
**THIS IS NOT AN EXPLOIT and must not be written up as one**: it is the operator's own secret, in their
own local database, by their own declaration. **THE CONSEQUENCE THAT MATTERS IS FOR PLANNING:** any
droplet asserting "no secret value reaches `settings.db` by ANY route" is asserting something FALSE, and
refusing a future `command`-source argv would NOT make it true, because ordinary harness argv remains an
equivalent route. A shape-based argv refusal is probably the WRONG remedy — argv legitimately carries
model names, paths and flags, and the env-var-name paste-shape refusal has no honest analogue here.
Owned by `D25-ARGV` (research + recommendation, not implementation).

**A CAPABILITY BOUNDARY IN OUR OWN TOOLING WAS MEASURED OPEN, AND ONE LEG IS NOW CLOSED.**
`.claude/hooks/subagent_gate.py` is what makes "git is orchestrator-only" and "planner and QA
personas do not write files" true rather than merely stated. A lens EXECUTED five bypasses.
`INTERPRETERS` was a literal name set matched on basename, so `python3.13` was not `python3` and a
write-confined persona wrote a real file; that is fixed — `CONFINED_TOOLS` is now an ALLOWLIST, which
refuses what it has never heard of, and `busybox`, `perl5.34` and `ruby2.7` deny with it.
**ALL FOUR NAMED BYPASSES ARE NOW CLOSED — `TG-F3` (dash-leading redirect targets), `TG-F4` (command
substitution hiding `git push` and writes), `TG-F5` (compound syntax walking past the git rule) and
`TG-F6` (node records writable as `.JSON` on this case-insensitive volume or through a symlink) are
all `complete`.** `TG-F7`, the silent fail-open on an undecodable payload, is `pending` and is the
one that remains. **The cross-family lens was NOT obtained here — Sol failed twice — so all of this
is same-family evidence and is recorded as such.**

**CASCADE STATE — every row below re-derived with
`python3 -B .claude/skills/cascade/check_nodes.py <dir>`; re-derive again before acting.**
GREEN: `00-pdfcaps` 0. EMPTY: `02-demo-flag`, `04-doc-consol`.
RED, with problem counts: `01-t0-eviction` 56 · `03-emb-batch` 193 · `05-tooling` 18 ·
`06-gate-fix` 23 · `07-seal-enforce` 295 · `08-seal-migrate` 46 · `09-toolgate` 1587 ·
`10-mcp-vector` 320 · `11-gdd-reach` 5 · `12-mvp-parallel` 22 · `13-d25-slice` 6 ·
`14-temporal-proof` 381 · `15-capability-mint` 97 · `16-community-detection` 2 · `17-mv-defects` 65 ·
`18-d25` 14 · `19-embed-split` 10 · `20-temporal-range` 16 · `21-run-assembly` 2 ·
`22-web-ingest` 1 · `23-cascade-writes` 8 · `24-lsp-ingest` 3 · `25-doc-ingest-defects` 2.
**24 cascade directories carry records; 1 GREEN, 23 RED, 3172 problems total.**

**TWO RULINGS RESET THE INGEST TRUST MODEL — read DL-249 and DL-250 before touching ingest or
writing any brief that mentions trust.**
- **DL-250 (supersedes DL-249's never-execute clause): MVP ingestion RUNS CODE.** LSP-assisted edge
  resolution is MVP-REQUIRED, and language servers execute `build.rs`, proc-macros and plugins.
  MVP builds **NO trust machinery** on the ingest path and ASSUMES its input is trusted. **The
  control is a WARNING, not a gate**, and it now ships on the `hylla_ingest` tool description and
  `hylla ingest repo --help`. Per-artifact trust state (each artifact carrying its own trusted flag)
  plus sandbox isolation are ROADMAP — together they are what REPLACES the assumption.
- **The axis is EXECUTION, never visibility.** Reading bytes does not run them; GDD assumes an
  already-trusted repo by construction. `HYLLA.md:248-249` already said falsifiers do NOT hunt
  untrusted-repo exec vulns on GDD paths. **A prior session briefed three lenses that the GDD trust
  boundary was "the one substantive risk" and all three confirmed the premise their briefs supplied.**
  Those verdicts carry retraction comments; do not read them as three independent corroborations.
  `.claude/skills/cascade/SKILL.md` now requires a brief to give the RULE and the BYTES, never the
  conclusion, and never a pre-assigned severity.

**`bage` IS PINNED AT `v0.8.6` (`Cargo.toml:44`), tagged at `b49ce15` on `main`.** It carries the
PUBLIC TYPED LSP QUERY SURFACE — `definition`, `type_definition`, `prepare_call_hierarchy`,
`outgoing_calls`, `position_at` — plus the persistent `LspPool`, and now `await_ready` with a typed
`LspError::ReadyDeadline`. **The raw `call`/`notify` transport stays PRIVATE by design**: exporting it
would let every caller invent its own request shapes. Verified end to end before the bump: bage
359/359 with fmt+clippy clean, CI (check + analyze + CodeQL) watched to completion, then hylla
`cargo check --workspace --all-targets --all-features` clean and 889/889 across
`hylla-ingest`/`hylla-gdd`/`hylla-mcp`. **`bage`'s own manifest still says `0.7.0` at this tag —
resolve by TAG, never by its self-reported version.**

**WHY `await_ready` EXISTS, because a consumer that does not know this will ship a silent downgrade.**
An executed probe drove real rust-analyzer and typescript-language-server through ~25 sessions and
found that a server STILL INDEXING and a server that RESOLVED NOTHING are indistinguishable on the
wire — both are a successful response carrying an empty result, and `null` versus `[]` does not
separate them either. `QueryDeadline` never fired once, because the retry loop retries only on `Err`.
The docstrings claiming an empty result distinguished those cases were FALSE and were corrected in all
four query methods and in the error variant's own docs. **No `$/progress` token is a valid readiness
gate** — `rustAnalyzer/cachePriming` is neither necessary nor sufficient, and there is no `Indexing`
token at all. Probe-until-answered is the only mechanism that worked.

**THE TOTAL IS DOMINATED BY ONE RULE THAT DOES NOT MODEL COMPLETION, so read it as telemetry and
never as a defect inventory.** The shared-file collision rule emits 2857 of those problems, and 749
of them name only TERMINAL nodes — an ordering edge to a node that has already run orders nothing,
which is the reasoning the checker itself applies on the DL-212 barrier. `09-toolgate` alone emits
1544 collision problems, of which 210 are complete-versus-complete and 1028 pair a complete node
against a pending one; only 306 are two live writers. **Do NOT drive these counts down by adding
edges to finished work — that manufactures barriers and was reverted once already.** The fix is
`23-cascade-writes/CW-N8`, which teaches the rule to skip pairs that can no longer write. A count
RISES when a
refuting verdict lands, because a failed twin is a terminal blocker until its rerun is minted — so a
rising number can mean the lenses are working, and only the per-directory BEFORE/AFTER delta around
a specific edit tells you whether that edit helped.

**SEAL CENSUS, re-derived by enumerating `kind: "seal"` records.** **36 seal records across 32
directories — the "exactly one seal per directory" claim is FALSE**: cascade 26 carries FOUR, and 27
and 30 carry two each. **SEALED = NINE: `GF-SEAL` (06), `SE-SEAL` (07), `TG-SEAL` (09), `MV-SEAL` (10),
`GR-SEAL` (11), `MD-SEAL` (17), `CW-SEAL` (23), `DD-SEAL` (25), `EV-SEAL` (29).** **UNPASSED = 27: 19
`pending`, 1 `in_progress` (`CM-SEAL`), and SEVEN `failed`.** **The `failed` bucket is the
operationally important one and did not exist when this census was first written — a `failed` seal is
TERMINAL and needs `node.py rerun`, not waiting on.** DL-212 bars builders behind a seal that can still
pass; a seal blocked by a terminal record CANNOT pass, and building past it requires a recorded DL-237
exit (DL-280). `GR-SEAL` passed under ruling R62 after round 2
split proof-SUPPORTED against falsification-REFUTED: the refutation's BLOCKING was a stale twin
`acceptance` field, not an invalid grading — both r2 twins were dispatched with `GR`'s live
two-clause contract embedded verbatim in their prompts.
**PENDING PLAN-QA TWINS — the predicate is `kind` starting `qa` AND `qa_phase == "plan"` AND
`status == "pending"`, stated so the number is re-derivable rather than asserted: 59**, spread
`00`=2 · `02`=2 · `04`=2 · `10`=2 · `14`=11 · `16`=7 · `17`=2 · `18`=5 · `19`=20 · `21`=1 · `22`=1 ·
`24`=4. **Re-derive with `rg -l '"status": "pending"' --glob '*plan-qa*.json' docs/cascades/` —
NEVER `grep`, which is `ugrep` here and whose rejected flags print nothing, reading exactly like a
clean zero-hit result.** A twin that is `failed` is NOT in that set: it is TERMINAL and needs
`node.py rerun <dir> --id <failed-twin>`, which mints the `-rN` and REPOINTS dependents.
**FIFTEEN cascades sit PAST DL-237's two-round PLAN-QA cap** — `00`, `03`, `14`, `15`, `16`, `17`,
`18`, `19`, `21`, `22`, `24`, `26`, `27`, `28`, `29`. They may NOT take another lens round and need a
SPLIT or BUILD-THE-STABLE-HALF ruling instead. **`31` is AT the cap, not past it.** `23` and `25`
carry `-r3+` files that are BUILD-QA, which DL-237 does not cap — do not read them into this list.
**Re-derive the list mechanically, never from this sentence:**
`ls docs/cascades/*/*plan-qa-*-r[3-9].json | cut -d/ -f3 | sort -u`.
**THE LIST'S FUNCTION IS TO BAR DISPATCH.** Dispatching any target whose plan-QA twin is a pending
`-r3+` is a DL-237 violation. **TWENTY-SIX such twins are pending right now**, across `14`
(`TP-2-A-11-r5`, `TP-2-A-11-S1-r5`, `TP-2-A-11-S1-D2{,-1,-2,-3}-r4`, `TP-2-A-8f-r4`), `16` (`CD-r3`,
`CD-r5`, `CD-3-r4`, `CD-4-r3`, `CD-5-r3`), `17` (`MD-r4`, `MD-r5`), `18` (`D25-proof-r4`,
`D25-R-{fals-r7,proof-r4}`, `D25-S-{fals-r7,proof-r4}`), `19` (`ES-proof-r7`), `21` (`RA-r4`), `22`
(`WI-r4`) and `24` (`LI-r3`, `LI-proof-r3`, `LI-F-r3`, `LI-F-r4`). Check the target's own dir before
dispatching from the split-verdict backlog below.
**`18`, `26`, `27` and `31` have TAKEN their exits** and are therefore RED BY CONSTRUCTION (DL-280) —
do not "fix" their checker failures and do not mint replacement seals.

**THE NEXT DISPATCH WAVE, WITH ITS SERIALIZERS DERIVED FROM REAL MANIFEST EDGES (re-derive; do not
trust this list).** The co-scheduling rule is TRANSITIVE through path deps, and the edges that decide
everything are: `hylla-settings → hylla-config`; **`hylla-mcp` AND `hylla-cli` each depend on BOTH
`hylla-config` and `hylla-settings`**; `hylla-fe-api` (the Playwright devserver) depends on
`hylla-config` + optional `hylla-settings` but **NOT `hylla-mcp`**; and **`hylla-harness` depends on
NEITHER config nor settings** — only `hylla-audit`, `hylla-workflow`, `hylla-llm`.
**`CW-GATE` RUNS FIRST AND ALONE** — every subagent EXECUTES `.claude/hooks/subagent_gate.py` on every
tool call, and §11 records a near-miss where editing a file under four concurrent readers produced a
traceback that did not match the bytes on disk. No other subagent may be in flight.
**WAVE 1, four CONCURRENT and mutually conflict-free:** `D25-SEED` (hylla-harness, isolated) ∥
`MD-VEC` (hylla-mcp; nothing else in the wave compiles mcp) ∥ `FE-2` (the ONE Playwright slot) ∥
`ECR-10` (`.github/workflows/ci.yml` — no crate, no browser).
**WAVE 2, each blocked by a NAMED serializer, not by ordering habit:** `HS-4` mutates
`hylla-settings`, which the Playwright devserver AND `hylla-mcp` both compile — so it cannot run
beside wave 1. `CM-10-B` is `hylla-mcp`, same crate as `MD-VEC`. `CM-5-DOC` is `hylla-cli`, which
compiles both mcp and settings. `D25-ARGV` touches `harness.rs`, the SAME FILE as `HS-4`. `ECR-14` is
the second Playwright agent. **`SRC-1→SRC-5` go LAST**: `hylla-config` is the deepest sink and
mutating it blocks settings, mcp, cli and fe-api at once.

**SPLIT-VERDICT BACKLOG — the routing surface is 131 DISTINCT TARGETS, and the intuitive query
OVERSTATES IT BY ~2×.** A node marked `complete` under a twin that REFUTED it is not done: one lens
refuting IS the verdict. Re-derive by matching twins to targets WITHIN a cascade dir, and **match on
`verdict == "refuted"`, NOT on the verdict CONTAINING "refut"** — 23 PROOF twins carry
`supported (SUPERSEDED by the paired refutation)` and are swept in by the loose match. Also collapse
per-target: up to four `-r2`/`-r3` twins can stand against ONE target. Cascade 10 is **26** targets,
not the 73 twins a naive count reports.
**THE SUPERSESSION PASS IS DONE and moved the number again: 20 targets RETIRED, leaving 115 DISTINCT
TARGETS genuinely open.** The rule: group twins by (cascade, target, lens family), take the LATEST
round, and if that round is SUPPORTED the earlier refutation is superseded. Spread of the remaining 115:
`10`=**19** · `17`=**21** · `23`=16 · `25`=8 · `15`=**0, fully triaged** · `29`=**7** · `12`=5 · `07`=4 ·
`09`=4 · `03`=3 · `18`=3 · `27`=3 · `13`=2 · `28`=2 · `31`=2 · `01`=1 · `06`=2 · `11`=1 · `26`=1.
**THREE of those were re-measured this session and ALL THREE had drifted** — `17` was recorded as 25
and is 21; `29` was recorded as 4 and is 7; `10` was recorded as 22 and is 19. Re-measure the cascade
you are about to work; do not trust the row. **Cascade 10's 19 are ALL `complete`-under-refutation**,
spread `hylla-mcp`=4 · `hylla-ingest`=2 · `hylla-test-support`=2 · `hylla-fe-api`=2 · `hylla-cli`=2 ·
one each in `hylla-model`, `hylla-storage-libsql`, `app/src-tauri`, plus 3 mixed and 1 crate-less. **Cascade 17's 21 are ALL `complete`-under-refutation**, spread `hylla-cli`=5 · `hylla-config`=4 ·
no-crate=3 · `hylla-fe-api`=3 · `hylla-settings`=2 · `hylla-model`=2 · two mixed — so it splits into
clean per-crate lanes, but `hylla-config` is the sink and goes last.
**So the honest progression is 269 (naive) → 131 (dedup + drop superseded proof twins) → 115 (latest
round supported). Re-derive rather than trusting any of those three.**
**CASCADE 15 IS FULLY TRIAGED (all 7) — AND THE RESULT GENERALIZES: A REFUTED VERDICT IS A CLAIM WITH
A TIMESTAMP, AND THE COORDINATES GO STALE FAST.** Byte-verified at HEAD: `CM-8`'s name-shape oracle,
`CM-7-2`'s hand-written column list and `CM-7-3`'s undetectable `main`-branch fallback were **ALL
repaired by LATER nodes without their originating verdict being revisited** — `CM-8` by `CM-10`'s
`no_dependency_path_reaches_the_minting_crate`, `CM-7-2` by a lock that now SCANS the table's real
columns off the stored row, `CM-7-3` by a persistence test driving a distinctive non-`main` branch and
asserting the round-trip. Acting on any of the three unchecked would have "repaired" CORRECT code.
**RE-DERIVE EVERY FINDING AT HEAD BEFORE DISPATCHING FROM THIS BACKLOG; expect a material fraction to
be already closed.** What actually survived cascade 15 was RECORD defects — mostly one planner defect
of mine repeated across `CM-3`, `CM-5`, `CM-7-1/2/3`: **multiple independent ORACLES in one droplet**,
where splitting the CLAUSES was mistaken for compliance, but DL-241/242 range over OBSERVABLES, not
clause count. Only TWO real work items came out: `CM-5-DOC` (a docstring justifying the bare-token
print on shell-history grounds that do not hold — the operator pastes the token into the next command
anyway) and `CM-10-B` (the lockfile identity oracle leaves ~1,730 versionless edges' target VERSION
ungraded, and its shared reader can silently SHRINK the graded set — two executed mutants survived it
across a `cargo clean`). **A 7-target cascade yielded 2 droplets and 5 record corrections; budget the
remaining ~108 accordingly.**
**CASCADE 10 TRIAGED AT THE RECORD LEVEL (19 targets, all `complete`-under-refutation). UNLIKE
CASCADE 15, MOST OF THESE ARE REAL AND OWE WORK** — the already-fixed rate does NOT generalize.
Two resolved outright: `MV-B6d` needs NO code change (its premise demanded automatic checkpoint
cleanup, which **DL-234 REPEALED** — hard-fail-until-manual-abandon IS the ratified behaviour, so the
NODE was stale, not the code); `MV-V-h` owes a re-cut but is **deferred behind `MD-VEC`**, same crate.
**FOUR ARE PLANNER DEFECTS OF MINE, and all four mean the node was never actually graded:**
`MV-B4-e2` carries `MV-B4-e1`'s acceptance array VERBATIM — the three observables its own objective
names appear in NO clause, so an inert migration satisfies it. `MV-B5b` demands a compile-red
before-state **that never existed** (`LiveFeApi::new` kept one argument; the wiring is a builder
method), and a clause whose before-state is unreproducible in principle cannot be discharged by any
twin. `MV-B5h`'s prescribed mutation **cannot go red** — it merely reaches another pre-write refusal —
and **the node's own record REPORTS the mutant green and the clause was kept anyway.** `MV-V-h`'s five
clauses all permit prose escape ("say", "state why not").
**THE REST ARE REAL, and they cluster into one class — a check that cannot fail:** `MV-B6e-1`
(`contains(1)` is satisfied by the candidate `1000000` — textbook substring oracle), `MV-V-e` (the
oracle is one-directional plus a `names.len() >= 20` FLOOR, so **removing a real documented name stays
green** — a floor is not a set comparison), `MV-D-b` (cannot distinguish one cascade from two
independently rebuilt), `MV-D-c1` (an empty node page proves neither the schema nor that other tables
are rowless), `MV-D-b3` (substring trap, byte-verified). Plus four behavioural: `MV-B4-e1`/`e1a` — the
"unreachable from production" claim is **FALSE**, because `test-doubles` is a PUBLIC cargo feature
exposing `pub mod testing`, so a consumer enabling it reaches the double (the tier-claim class);
`MV-B4-e4` — the correction **violated its own clause**, replacing a comment with one naming a DL
number the clause forbids; `MV-B4-e4a` — an uncancellable, sequentially blocking detached thread;
`MV-B5j` — the gate omits `--cargo-profile release`, and the lock only observes the compiled-out guard
under that profile, so a `debug_assert!` downgrade passes.
**⚠ `MV-B6e-2` (remedy string interpolating `artifact_id`/`branch` into a shell command unescaped) is
NOT YET BYTE-VERIFIED BY ME** — the strings I found are a static example and a description, not an
interpolated command. Re-derive before believing it either way.
**A SAMPLING WARNING THAT MATTERS MORE THAN THE COUNT:** a 16-target byte-verified sample skewed
heavily ALREADY-FIXED, and that is an ARTIFACT — the items cheap to settle are exactly those whose
defect is a single byte-checkable predicate, which correlates with having been fixed. **The
cheap-to-check bucket is not a random draw from the expensive one; do NOT extrapolate that rate onto
cascades 23 and 25**, which are almost entirely UNDECIDABLE-CHEAPLY and whose claims are all
*a checker fails to range* — the dominant defect class here, settleable only by executed mutants.
Cascade 15 (9 targets, `admission`/token-dense) is the next to triage; 49 targets across 15, 03, 12,
01, 07, 28 and 09 have had no read at all. **The split needs `parent` writable, which is
`23-cascade-writes/CW-N6`. That is why cascade 23 is the critical path for the other five.**
`CW-N3` SHIPPED and is the rung below it: `node.py replace --field context_blocks` now rewrites a
whole block set through `_parse_blocks`, so `anchor_state` survives by construction and a stale
anchor can finally be RE-POINTED rather than only added to. That matters beyond its own cascade —
every edit to `node.py` shifts every `context_block` ref aimed at it, and until now nothing could
drop one. **The anchors already recorded across `docs/cascades/` are stale by exactly that
mechanism and have not yet been swept.**

**ORCHESTRATOR RULINGS R48-R54, binding on cascade 20 and downstream.**
- **R48** — eviction work retires to `01-2026-08-09-t0-eviction`. `TR-CLOSE-A` and `TR-CLOSE-B` are
  WITHDRAWN: they rebuilt the shape DL-228 killed (`docs/MVP_DECISIONS_LOG.md:7788-7790`, arm (d)),
  and rested on `resolve_file_root_kinds` (`crates/hylla-config/src/ingest.rs:34`), which has ZERO
  production callers — its only callers are that module's own tests plus the `lib.rs:34` re-export.
  They would have landed INERT. `TR-CLOSE` keeps C and adds D for the GDD working band.
- **R49** — the scope triple leads the sort on the RANGE branch ONLY. The unscoped-HEAD paging skip
  is a **LATENT PORT-BOUNDARY HOLE**, not a live wrong answer: `NodeId` derives `Deserialize`
  (`crates/hylla-model/src/ids.rs:22`), so a caller can mint one across the port. Do not restate it
  as a live defect without new evidence.
- **R50** — WITNESS C stays.
- **R51** — the collapse detector breaks a currently-green test. That test is REWRITTEN, never deleted.
- **R52** — `TR-FILTER-GITRANGE` is scoped to the demonstrated contradiction, nothing wider.
- **R53** — the `version_start`/`version_end` → `snapshot_*` re-spelling (DL-219) is an
  ORCHESTRATOR-OWNED SWEEP, not a find-and-replace. Records QUOTING pre-rename bytes keep their
  spelling.
- **R54** — ship the workflow DEFINITION asset. HYLLA.md §1's first rule requires it, and it pays
  down the DL-196 compiled-variants debt inventoried in §4b rows 4-6.

**THE GIT AXIS IS A SILENT WRONG ANSWER.** `resolve_git_hash_range`
(`crates/hylla-mcp/src/tools/resolve.rs:298-317`) delegates to `resolve_git_hash` (`:472-491`), which
reads `m.snapshot` at `:487` and NEVER `m.version`. A git range therefore orders by INGEST ARRIVAL,
not commit topology, so `c1..c2` can swallow `c3`. `TR-FILTER-GITRANGE` owns it.

**THE COMPOSITE-INDEX GAIN IS SHAPE-DEPENDENT — evidence `docs/evidence/TR_INDEX_PROBE_RATIOS.txt`.**
RANGE shape: nodes 1.59x wide / 9.15x narrow, edges 1.30x wide / 5.82x narrow. OVERLAP — which R45
made the DEFAULT — is 1.23x wide and NEGATIVE 0.87x narrow, and the no-`ORDER BY` variant degrades to
`SCAN nodes`. Fixture is SYNTHETIC (24,194 nodes / 23,994 edges, single-shot microseconds on one
machine): **direction and order of magnitude are the evidence, never the microsecond figures.**
TR-INDEX's justification therefore rests on the NON-DEFAULT shape and is unresolved.

**THE LARGEST BLOCKER IS PROCESS, NOT CODE. 16 OF THE 22 NON-EMPTY CASCADES CARRY AN UNPASSED
SEAL** — 15 `pending` plus `CM-SEAL` `in_progress`. Every non-empty dir has exactly one seal node;
none is missing. DL-212 makes the seal unconditional and prospective, so every builder in those 16 is
barred however finished the tree looks. **Sealed, and ONLY these six: `GF-SEAL` (06), `SE-SEAL`
(07), `TG-SEAL` (09), `MV-SEAL` (10), `MD-SEAL` (17), `CW-SEAL` (23).** Re-derive by reading `kind: "seal"` nodes,
never from this line. **Clearing seals is the highest-leverage work available; no amount of
building moves past it.**

**READ THE RED COUNT BEFORE REACTING TO IT.** Nearly every remaining problem is ONE class and it is
not a defect class: a lens refuted a target, so the agreeing lens's verdict no longer counts and the
target stays red until BOTH rerun rounds execute. That is the tool reporting owed work, not broken
work. The exceptions worth acting on are named in the blocks above.

**TWO SEALS WERE MISSING ENTIRELY, WHICH MEANS EVERY BUILDER THOSE CASCADES EVER DISPATCHED RAN WITH
NO WHOLE-TREE CHECK.** `00-pdfcaps` and `05-tooling` each carried ZERO seal nodes against DL-236's
requirement of exactly one. Both now have one. `pdfcaps` is the cascade that PROVED the seal must be
unconditional at any depth — it is two levels deep and got no check at all under the old depth-3 rule.

**`check_nodes_test.py` IS 134/134 AND ITS UNMUTATED BASELINE IS GREEN.** `SE-B23` decoupled the
fixture and is `complete`: it is SYNTHESIZED, never a live cascade directory
(`.claude/skills/cascade/check_nodes_test.py:8-11`), and no `SRC` symbol exists in the file. Records
in it carry `PC-` prefixed ids purely by naming convention — reading those as live pdfcaps records is
a trap.
**THE CAUSE OF THE FORMER 50 FAILURES WAS THE FIXTURE GENERATOR, NOT THE RULES, and it was two
defects rather than fifty:** `_rec()` emitted no `seams` key, and build-QA twins were minted
`parent=None` while their target carried a real parent, so the reference cascade tripped two rules
the checker had since gained and every GREEN-expecting case failed off that red baseline. Both are
repaired; `_rec` now emits `seams` at `:43`. Grade this suite DIFFERENTIALLY — record the failing
test NAMES before and after a change and report the DIFFERENCE; an absolute count is not the oracle.

**THE VALIDATOR ITSELF HAS SIX MEASURED FAIL-OPENS, found by executing mutations rather than reading.**
The worst was that two proof twins passed as a proof/falsification pair, which defeats the two-lens
policy outright — that one is FIXED (`SE-B16`, falsifier red). Still open: orphan QA `target_id`s pass
(`SE-B17`), a null `context_blocks` reads as empty (`SE-B18`), four malformed shapes abandon the sweep
with NO `RESULT:` token after computing every diagnosis (`SE-B19`), a right-edge partial capture binds
(`SE-B20`), a whitespace-only `anchor_text` certifies nothing (`SE-B21`), and a DUPLICATE `blocked_by`
entry reports a false CYCLE (`SE-B24`, latent — zero records carry one today).

**THE FINDING THAT RECURS ACROSS EVERY CASCADE, and the one to hunt first in any new work: AN ORACLE
THE VALIDATION PLAN NEVER EXECUTES.** Measured five separate times today. A `compile_fail` doctest
invisible to nextest, because nextest does not run doctests. An `rg` oracle in a plan whose only step
was `cargo check`, which cannot fail on a false comment. An "on-disk libsql" claim resting on a
helper that calls `open_in_memory`. A scope guard forbidding hunks outside one file with no diff
check to see them. And a "replay adds nothing" guard graded by set equality over an IDEMPOTENT
writer, so the misplacement it exists to catch leaves the set unchanged and stays green. The clause
reads correct in every case; nothing runs it.
- `15-2026-08-28-capability-mint` — problem count in CASCADE STATE above. Four of the five build-QA
  falsification twins carry verdicts. What remains is CM-8, whose
  oracle was REFUTED: `mint_shaped` filters tool NAMES against three substrings, so a tool called
  `hylla_issue_token` reaching the mint would leave it green. The shipped tree is clean —
  `hylla-mcp` declares no `hylla-runtime` dependency — so the ORACLE is what failed, not the
  boundary. `CM-10` re-aims it at the dependency edge. The former same-class list read: `CM-7-1`, `CM-7-2`,
  `CM-7-3`, `CM-8`, `CM-9` are `complete` while both build-QA twins of each are UNRUN (DL-213). The
  code shipped ahead of the QA that grades it.
- `17-2026-08-28-mv-defects` — RED: SPLIT VERDICTS plus one ambiguous anchor on `MD-37`. **ZERO
  seal-reachability failures remain.**
- `14-2026-08-28-temporal-proof` — problem count in CASCADE STATE above. **THE SEAL IS DOWN**: `TP`, `TP-2` and `TP-2-A` each
  carry a SPLIT VERDICT where a proof twin stands sealing while the falsification twin refuted the
  same contract. **No builder may dispatch behind it.** Rerun twins are wired: on `TP` and `TP-2` the
  `-r3` proof twin is `pending` and UNRUN while the `-r3` falsification twin has already refuted; on
  `TP-2-A` both `-r3` twins have run and still split.
- `13-2026-08-27-d25-slice` — RED: `TS-A1` and `TS-C1` each carry a SPLIT VERDICT at build-QA, and
  `TS-A1`/`TS-C1`/`TS-S3a` are `complete` behind a `pending` `TS-SEAL`. Both are TERMINAL: `complete`
  and `failed` are terminal in `node.py`, so this directory cannot reach checker-green by any repair.
  **Ruling R64 closed plan-QA at round 2 and records TS as a RETROSPECTIVE record, not a plan that
  gated work** — the observers for clauses 1-3 resolve at `d0cfd444^`, the parent of the commit that
  introduced the records, so an inert implementation passes them. The two lenses CONTRADICTED each
  other here and the orchestrator re-derived it: the proof lens read commit DATES and called them
  post-plan, Sol read ANCESTRY and was right. Repaired in the same ruling: a title still asserting the
  retracted spawn-an-agent scope, a clause claiming reuse of a private validator that does not exist
  (validation is inline in `EnvVarName::parse`), and "the one AgentRoute" where there are two, both
  in tests.
- `12-2026-08-27-mvp-parallel` — RED: four SPLIT VERDICTS at build-QA (`MP-ENRICH`, `MP-RANK`,
  `MP-READ`, `MP-SEARCH`). `MP-SCC`'s red-then-green is EXECUTED and preserved at
  `docs/evidence/MP_SCC_RED_GREEN.txt`; `MP-RANK` and `MP-SEARCH` have remediation droplets
  (`MD-18`, `MD-19`); `MP-ENRICH` and `MP-READ` are temporal-attribution defects — the properties
  hold in HEAD.
- `11-2026-08-27-gdd-reach` — RED: `GR-B1a` carries a SPLIT VERDICT, and both `GR-B1` twins are
  `blocked_by` a FAILED and therefore terminal `GR-B1` — block on the replacement rerun, never the
  failed record. `GR-B1b`'s two literal payloads are at
  `docs/evidence/GR_B1B_GATE_LIFT_PAYLOADS.txt`.
- `10-2026-08-26-mcp-vector` — RED; problem count in CASCADE STATE above. The two `MV-B6e` twins are
  recorded superseded, its target having been split into `MV-B6e-1/-2/-3`, all shipped.
- `16-2026-08-28-community-detection` — RED: `CD` and `CD-3` carry SPLIT VERDICTS at plan-QA.
  **No COMMUNITY-detection algorithm exists**: no Louvain, Leiden, modularity, Infomap or SBM
  anywhere in the tree, baseline `docs/evidence/CGRENAME_BASELINE.txt`. Topological code DOES ship —
  `crates/hylla-enrich/src/scc.rs:20` uses `petgraph::algo::tarjan_scc` — so never state the absence
  unqualified.

**THE §2.1 GATE WAS RUN IN FULL AND PASSED AT `4837f570`, WHICH WAS THEN PUSHED (2026-09-02).**
`GATE_RESULT: PASS`, exit 0 — the only thing §2.1 accepts. Every tier executed: env-guard · fmt ·
`clippy -D warnings --all-targets --all-features --workspace` · discovery · six partitions ·
doctests · coverage · size · and BOTH blind surfaces. **Measured: 3005 tests run / 3005 passed
(1 leaky) / 17 env-gated skips; coverage 93.73% lines against the 70% floor; `app/src-tauri` 363
passed / 0 skipped; Playwright 115 passed / 68 skipped.** Hosted `ci` concluded **success on
`4837f570`**, the exact pushed SHA.
**THE SKIPPED TIERS, NAMED — a reported SKIP is not a false pass, but it is not a pass either.**
(1) **slim-sidecar size check SKIPPED** — "pending Q4 feature matrix"; the full-CLI check PASSED at
**37.83 MiB against the 38 MiB goal in force AT THAT TIME, 0.17 MiB of headroom.** ⚠ **BOTH FIGURES
ARE SUPERSEDED — the goal is now 40 MiB (DL-252, landed in `xtask/src/size.rs`) and the current
headroom is 2.15 MiB. Re-derive from `cargo xtask size`; do not read a size figure out of this
paragraph.** The tightness concern below was real at 0.17 MiB and is what motivated the bump
(DL-111: a measured goal, so that is a rebaseline conversation, never a
veto). (2) **Playwright's 68 skips are the documented default-run skips** — `search.spec.ts` and
`graph-scale.spec.ts` need the devserver run with `--db` on the DL-104 fixture, so **a green e2e
tier is NOT evidence for FE2 search or FE3b scale**. (3) 17 env-gated workspace skips.
**`coverage` IS A SEPARATE NIGHTLY-SCHEDULED WORKFLOW AND DID NOT RUN ON THIS SHA** — the 93.73%
above is the LOCAL gate's measurement. Do not read hosted `ci` success as covering it; that exact
conflation has produced a false claim in this file before.
**RE-DERIVE BEFORE ACTING ANYWAY:** `git fetch origin` then `git rev-list --count origin/main..HEAD`,
and `gh run list --limit 5 --json conclusion,headSha,name`. A count read without a fetch establishes
only that nothing LOCAL is unpushed. This is the file's ONLY push-state block, and the numbers above
are a dated measurement, not a standing claim.
**A SOL-REPORTED RED ON THAT SAME TREE WAS A SANDBOX ARTIFACT, NOT A REGRESSION** — 31 failures that
reproduced ZERO times outside the sandbox, because port binding is denied there (DL-248).

**ROOT CAUSE DIAGNOSED AND THE FAILURES ARE PRE-EXISTING — NOT product regressions.** Structural since
`ba2f9b6f` (2026-08-27), when the tier stopped reusing an operator-run devserver. `playwright.config.ts:165-177`
starts the devserver `--seed-fixture` with NO `--db`, so `devserver.rs:160-173` opens IN MEMORY and
`:189-196` seeds only `crates/hylla-model/src` as the single artifact `hylla-fixture/hylla-model` —
while `search.spec.ts:31` deep-links to `hylla@main` and `graph-scale.spec.ts` targets 65,275
declarations. **The FE is behaving correctly and must not be changed:** `useGraphData.ts:158` raises
`Unknown graph scope "hylla@main" — not in the ingested corpus`, captured verbatim in the failing
run's own accessibility snapshot, and `:152-154` documents why it fail-louds rather than rendering a
false empty. `graph-hud` never mounts, so every `bootGraph` spec falls over.
**So §2.1's "`step e2e` SUPPLIES ITS OWN BACKEND" is HALF TRUE, and the missing half is the defect:
it supplies the backend, not the corpus.**
**FIXED — `GF-B3`, commit `8e9c23bb`.** `app/tests/e2e/corpus-scope.ts` asks `GET /artifacts` and
SKIPS `search.spec.ts` and `graph-scale.spec.ts` naming the absent scope; a non-OK response THROWS,
so a dead backend cannot be laundered into a skip. Measured 16 failed → 1 failed, skips +21, every
skip named. The DL-104 fixture is 283 MB, gitignored and SHA-pinned, so provisioning was rejected:
`--db` alongside `--seed-fixture` would ingest into it and destroy the identity `graph-scale.spec.ts`
asserts. **Those two specs therefore guard nothing in a default run — a green `step e2e` is not
evidence for FE2 search or FE3b scale.** `app/tests/e2e/README.md` carries the reuse recipe.
**THE TIER'S FALSE-GREEN SURFACE IS CLOSED — `GF-B4` is `complete`.** `app/playwright.config.ts:24`
now sets `reuseExistingServer` from `HYLLA_E2E_REUSE_SERVER === "1"`, so reuse DEFAULTS FALSE and is
opt-in, and `:28-30` prints a DECLARED REUSE warning naming what the green then evidences. The former
`!== "0"` form defaulted TRUE and silently reused anything on `:4952`, so a developer with a dogfood
devserver passed where a clean machine and hosted CI failed on the same commit.
**THE CORPUS IS SHARED AND MUTATING under six parallel workers** — sibling specs POST `/ingest`
mid-run — so `artifacts.spec.ts:48` failed at mobile purely because mobile ran it first, at 1.3s,
before any sibling had ingested; it passed at the other two viewports. Owned by `GF-B5`.
**THE REMAINING FAILURES WERE A REAL, USER-FACING PRODUCT DEFECT — PROBE-CONFIRMED, DETERMINISTIC
10/10 IN BOTH PARALLEL AND SERIAL ARMS. FIXED, `MD-40`, commit `4c84f7db`** (`GraphCanvas.tsx`
records the pick point and reclaims a covered click within `PICK_OWNERSHIP_PX`, invalidated by any
user-driven zoom). The diagnosis is kept because it is the reason the fix is shaped as it is:
**DOUBLE-CLICKING A NODE TO FOLD IT SILENTLY DOES NOTHING WHENEVER THAT NODE SITS UNDER WHERE THE
DETAIL PANEL OPENS.** The FIRST click opens the panel; the panel then covers the click point and
SWALLOWS the second click. No fold, no error, no feedback.
`app/src/features/graph/NodeDetailPanel.tsx:144` is `fixed inset-y-0 right-0 … md:static md:w-80`, a
320px right-hand column at `md`+ and `fixed inset-0` full-viewport at mobile (`:137`). Measured at
tablet 768px: panel `x=448 width=320`, covers the pick point, `elementFromPoint` returns
`node-detail-summary-state` instead of the canvas, `foldedAfter=0`. At desktop 1280px the same scan
lands at `x=640`, the panel occupies `960..1280`, and the fold WORKS (`foldedAfter=1 hidden=1`).
**Viewport is not the cause — panel-versus-pick-point GEOMETRY is.** On a 768px window the panel is
42% of the canvas.
**RULED OUT BY THE SAME PROBE, so do not re-chase:** camera and world position byte-identical across
the gesture; re-hover returned the same node still `hasChildren=true`; the child exists via
`/graph_view` 200; ZERO `/ingest` ran, so the `graph_head`-refetch hypothesis is refuted outright; and
a control fresh-pick dblclick on an uncovered node folded correctly. The fold mechanism works — the
click never arrives.
**A SECOND, NON-USER-FACING DEFECT:** `getVisiblePointCandidates("foldable")` returns coordinates that
Cosmos's own pick does not resolve to the ids it names — desktop measured `hoverHits 3, idMatches 0`,
every candidate resolving to that node's childless child. Tablet mis-resolves identically and passes
only by coincidence, so `graph-canvas.spec.ts:511` is not exercising what it claims AT ANY VIEWPORT.
Owned by `MD-41`. ⚠ **THE "ONE REMAINING e2e FAILURE" CLAIM THAT STOOD HERE IS SUPERSEDED — §0-START
now records AT LEAST THREE distinct intermittent e2e failures.** — the oracle is `idMatches`, never a
green spec, because the spec already passes at two viewports without measuring anything.
**AND ONE GENUINE FLAKE, worth separating precisely because its neighbours are not flake:**
the sweep that `scanForNode` USED TO DRIVE cost ~12s serial and ~29s under six workers against a 30s
budget — passes landed at 28.8-29.5s, failures at exactly 30.0/30.1s. **`scanForNode` itself is GONE**
(`rg -n scanForNode app/tests/` returns ZERO; see the de-duplication block above), so the timing is
the surviving evidence, not a live symbol. Owned by `MD-42`.
The §2.1 gate is what gates a push; the slim-sidecar tier reports **SKIP**, never a pass —
`xtask/src/size.rs:132` prints it as SKIPPED pending the Q4 feature matrix, so no slim measurement
exists to have passed. The CLI goal is `MAX_CLI_MIB = 40` (`xtask/src/size.rs`), dev-ruled under
DL-252 and explicitly NOT a hard limit: a breach holds the checkpoint red pending review and is
answered by correcting bloat or by an honest measured rebaseline, never by cutting capability.

**REPLACE A WHOLE FIELD; NEVER FILTER IT AND NEVER ANNOTATE BESIDE IT.** The dominant defect class in
these cascades is a correction landing next to the text it contradicts — an objective still
prescribing what its acceptance forbids, a string filter matching one casing and missing another, a
parent contradicting its own children. **Regenerate every unrun QA twin from its target as the LAST
step of an edit round**, not at mint time: a twin authored at mint grades the plan as it was.

### WHAT LANDED, AND THE ONE INVARIANT THAT MOVED

**THE EVICTION KEY REACHES THE LOCATOR-LESS KINDS.** `evict_id_bounds`
(`crates/hylla-model/src/scope.rs:97`) mints the id families for an evicted path, and
`crates/hylla-storage-libsql/src/apply.rs:1617-1623` consumes them as a FIVE-ARM UNION — the
`file_path` equality arm plus four id arms (exact primary, primary-children range, exact
content-anchor, content-anchor-children range). UNION, never one OR'd predicate: the OR form plans as
a full SCAN once statistics exist. Measured: **no production path runs `ANALYZE`** — the only
occurrence is a `hylla-storage-libsql/src/vector.rs` test — so the degraded plan is reachable only out
of band. Corpus scope carries no artifact-id root, so it keeps the locator arm alone
(`apply.rs:1624-1626`). This is FK-1 arm (c) per DL-228; `T0-D1-a`, `T0-D1-b`, `T0-D1-d` and
`T0-D1-W` are `complete` and `T0-D1-c` is not.

**`ChangeSet::validate` VALIDATES ITS OWN SCOPE FIRST** (`crates/hylla-model/src/changeset.rs:81-88`)
— an `Artifact` scope is checked before any node or edge is. **It still does NOT cross-reference edge
endpoints against nodes**, so dangling edge targets remain permitted by construction.

**`SettingsError` IS BOXED AT ITS TWO api-key ARMS** (`crates/hylla-settings/src/error.rs:164`,
`:184`), keeping the crate's `Result` — the `Err` of every fallible call in `hylla-settings` and its
dependents — under clippy's `result_large_err` budget.

**FK-2's DECLARATION LAYER EXISTS AND NOTHING READS IT YET.** `INGEST_DEFAULTS_TOML` and
`resolve_file_root_kinds` ship at `crates/hylla-config/src/ingest.rs:18` and `:34`, re-exported at
`lib.rs:34`. **ZERO production readers** — only the crate's own tests. `T0-D2-a` and `T0-D2-K` are
`complete`; the rest of `T0-D2` is not.

**A PURE AGGREGATE BATCH PLANNER SHIPS AND NOTHING CALLS IT.** `BatchLimits` + `plan_batches`
(`crates/hylla-llm/src/batch.rs:35`, `:47`, re-exported `lib.rs:22`) partition per-item token counts
into contiguous index ranges. `max_batch_tokens` is `NonZeroUsize`, so a zero aggregate budget is
unrepresentable and the planner can neither loop forever nor degrade to a silently unlimited batch —
locked by a `compile_fail` doctest, which **nextest does not run** (§2.1's `step doctests` does).
**IT IS NOW WIRED IN PRODUCTION**: `crates/hylla-llm/src/guard.rs:160` calls
`plan_batches(&counts, config.batch)` and `:165` reads `config.batch.max_batch_tokens.get()`, both
above the `#[cfg(test)]` boundary at `:343`. That wiring is part of `EB-B4`'s uncommitted changeset.

**`.claude/hooks/subagent_gate.py`'s REDIRECT SCANNER NO LONGER CRASHES ON A DANGLING OPERATOR.**
`_redirections` tests lookahead by TUPLE membership, never substring (`:218-231`): an empty
end-of-segment slice is `in` every string, so the substring form matched nothing-at-all, walked the
index past the end and raised. The broad handler turned that into a DENY for any subagent
(`:513-541`), so the suite stayed green while the scanner it grades was crashing. `TG-R1b` is
`complete`.

**EMBEDDINGS REQUIRED now reports a truthful reason ON THE WIRE for a non-UTF-8 file.** A non-UTF-8
source yields TWO nodes — a locator-carrying decl and a locator-less `code.File` — and the file node
previously reported `NoContent`, which is FALSE: the file HAS content, it is merely not UTF-8. It now
reports `NonUtf8Source`, and `hylla_ingest`'s MCP output projects the whole `ineligible` population,
with a test that counts BOTH nodes on the SERIALIZED wire.
**Four consecutive claims that this invariant was closed had each been refuted; the fifth was
prevented by demanding the second node be counted.** The projection match is exhaustive with no
wildcard, so a new upstream reason breaks the build rather than degrading to silence.
**STILL OPEN, do not describe as closed:** `Vectorless` and `Unknown` collapse to the same `null` on
the wire, and nothing at the MCP boundary asserts the omission population is COMPLETE.

**A SUPERSEDED INGEST CHECKPOINT NOW REFUSES IN EVERY STATE, AND `hylla ingest abandon` IS ITS DOOR
(DL-240).** This took four attempts and each one taught what the last missed:
1. The bump to payload version 2 shipped without the reverse direction, so a finalized v1 row
   **wedged every pre-upgrade artifact**.
2. A tolerant carve-out fixed the wedge; the developer reversed it — fail-loud is the ethos.
3. The reversal had **no remedy at all**: every path hydrates first, and the only `DELETE` was scoped
   `AND state = 'applied'`. Widening `abandon` was ruled the door.
4. The error then named `abandon_ingest_candidate(...)` — **a Rust trait method an operator cannot
   run**. And fixing one copy of that string left a second copy in the adapter still naming it.
**Both renderings now come from ONE `abandon_ingest_remedy()` function**, so a third cannot diverge.
A cross-crate test compares the port and adapter renderings byte for byte, negative-controlled by
injecting a trailing space.
**The reusable form is in DL-240: "fail loud" is INCOMPLETE as a specification.** A hard failure is a
contract with the operator, void unless the recovery path exists and is reachable through the
product. **Check whether the door exists before deciding to close it.**

**A wedged checkpoint is now a 409 / `invalid_params`, not a 500 / `internal_error`.** Load-bearing,
not cosmetic: rmcp records that clients render `internal_error` **opaquely**, so the remedy text was
structurally unreachable to the operator. ~20 further variants remain misclassified — inventoried in
`docs/DEFERRED.md` AF53.

### THE ONE DEFECT CLASS THAT PRODUCED MOST OF THIS WAVE

**A value duplicated across a boundary, fixed in one place.** Three instances, none caught by review:
the fixture embedding DIMENSION (five sites), the fixture CAP (two sites, and raising one broke a
consumer suite), and the remedy STRING (two sites). In every case the fix that worked was not better
review — it was **removing the duplication so divergence became impossible**.

**THE ORCHESTRATOR'S OWN RECURRING ERROR, TWICE MEASURED:** scoping a droplet's validation to the
crate it EDITS rather than the crates that CONSUME the value it changed. `MV-B6a` shipped five red
tests that way; `MV-B5a-4` broke a `hylla-cli` suite the same way. **When a droplet changes a shared
constant, the consuming crates must be named for execution** — an embargo list written for cargo
contention is a correctness surface.

### OWED — THE BURN-DOWN

UNRUN build-QA twins, re-derived per directory: **16 in `toolgate`** · **12 in `seal-enforce`** ·
**8 in `mv-defects`** (both twins of `MD-38`, `MD-39`, `MD-41`, `MD-42`) · **4 in `gate-fix`** (both
twins of `GF-B3` and of `GF-B4`) · **2 in `capability-mint`**
(both twins of `CM-10`) · **1 in `emb-batch`** (`EB-B4-build-qa-falsification`).
**`mcp-vector` and `t0-eviction` now carry ZERO.** `gdd-reach`, `mvp-parallel` and
`d25-slice` carry ZERO unrun twins — what they carry is SPLIT VERDICTS, a different defect with a
different remedy.
`check_nodes.py` enforces this, and its rule reads the OUTCOME rather than `status` — a twin that
REFUTES correctly ends `failed`, and a rule keyed on `status` calls that unrun, which is the loudest
possible false positive.

**THE BURN-DOWN ITSELF MINTS NO FIX WORK** — a twin finding parks as a record on the node it grades.

**OWED TOOLING DEFECT — a retired node stays dispatchable.** `.claude/skills/cascade/node.py:27`
defines `STATUSES = {"pending", "in_progress", "complete", "failed", "blocked"}` with no `withdrawn`
and no `superseded`, so a node retired by ruling cannot be marked as such. **Three exist today:**
`TR-CLOSE-A`, `TR-CLOSE-B`, `TR-FILTER-NAV`.
Structurally MISSING twins and the fix droplets a finding earns are a different thing and are minted:
nine twins and cascade 17 came out of this burn-down.

**SOL COULD NOT RUN CARGO ON EITHER ATTEMPT** — EPERM on the gate build lock, once under contention
and once with no holder visible. Both times it derived findings that held when executed, and once
worked around it by running the already-built test binary. **This is the DL-238 cost, measured twice.**
Run Sol on a genuinely quiet tree, and expect to verify its findings yourself.

**SOL'S PROVIDER REFUSES SECURITY-FRAMED PROMPTS, AND `toolgate` IS ENTIRELY SECURITY WORK.** A
falsification dispatch asking Sol to find bypasses in `.claude/hooks/subagent_gate.py` returned
`turn.failed` with "This content was flagged for possible cybersecurity risk", 11 JSONL lines, exit 0 —
so the run LOOKS successful and `jq … | last` returns a PREAMBLE, not a verdict. **Always check `wc -l`
and grep for `.type=="error"` before reading a Sol result**; the empty-run trap (DL-209) has a
flagged-run sibling. Re-framing in neutral terms — a path-confinement helper for our own build tooling,
"examine whether the claim holds" rather than "attack the boundary" — is the workaround to try before
falling back. **The Opus fallback is same-family and must be declared as such in the verdict** (§5). The
standing rule to exhaust flags, settings and prompt structure before writing off a model applies here
too: this is a PROMPT-SHAPE limit, not a capability one.

### PARKED, ALL BYTE-VERIFIED, NONE FIXED

- **`docs/DEFERRED.md` AF52** — the fe-api `compile_fail` doctest seal passes VACUOUSLY: the control
  block imports fewer symbols than the sealed arm, so a variant rename breaks it for name resolution
  while `compile_fail` still reports `ok`. **`cargo xtask ci` now GATES on it**, which makes a vacuous
  check worse, not better — it is now cited as evidence.
- **`docs/DEFERRED.md` AF53** — the ~20 misclassified error variants.
- A `NoContent` rustdoc that still overclaims, in `hylla-model`, contradicting the code one screen up.
- The `hylla-cli` config-resolver tests carry six more `embedding_dim = 8` literals. They do not route
  to the fixture endpoint so they are not the divergence class — but they are the same magic number.

### RUN THESE IN PARALLEL — none blocks the above

- **`seal-enforce` — 13 unrun twins**, plus SE-C1 and the two cascade-root twins. It also carries six
  concurrency collisions on `.claude/skills/cascade/check_nodes_test.py` (`SE-B4a` against `SE-B14`,
  `SE-B15`, `SE-B5`, `SE-B5a`, `SE-B5b`, `SE-B9` — no blocker between them) and five `context_block`
  anchors resolving in range while pointing at code they do not describe.
- **`toolgate` — 5 unrun twins**, then RESTRUCTURE then build. Live defect: `2>&1`, `>/dev/null` and
  `>&2` are DENIED for every write-confined persona because `_redirect_target` hands `&1` to a path
  check. **Read DL-238 before planning** — it rules the OS sandbox supersedes the interpreter ban.
- **The DL-238 sandbox probe — staged and NOT run.** Layered settings at
  `docs/evidence/SANDBOX_CANDIDATE.json`. **PROBE FIRST, then enable** — dev-ruled. The two decisive
  checks: whether `allowWrite` ADDS to or REPLACES the default, and whether a shell write into
  `.claude/` is actually refused.

**DO NOT START, and say so if asked:** `seal-migrate`, `tooling`, `t0-eviction`, `pdfcaps`. All
have open work; none blocks the product goal.
**`emb-batch` NO LONGER GATES A PUSH.** `EB-B4` is `complete`, its changeset landed in `37d56ab8`,
the production tree is clean and the full workspace suite is green at HEAD. What `emb-batch` still
carries is an UNPASSED SEAL and one unrun build-QA twin — a process debt, not a broken build.

**READ FIRST, in order:** `docs/consolidation/PLAN.md` Part 2 (the wider orphan map) · this file's
remaining §0-START blocks, **re-deriving every count** · `HYLLA.md` §1.


**The product goal — EMBEDDINGS + VECTOR SEARCH END TO END THROUGH MCP — IS MET.** The blocks below predate that and describe it as unreachable; where they do, the START HERE section above supersedes them. The acceptance probe passed 2026-08-27 with a real model; evidence in `docs/evidence/MV_P1_MCP_VECTOR_E2E.txt`.

**`docs/consolidation/` is the evidence base.** Eight research slices plus `PLAN.md`.
`R1_CODE_REALITY.md` is the anchor — a WIRED / ORPHANED / NOT BUILT map, 22 / 14 / 2.

**⚠ ITS HEADLINE FINDINGS ARE PARTLY REFUTED. Do not act on findings 1-4 without re-deriving.**
- Finding 1 (vector search ORPHANED, no MCP tool) — **REFUTED.** `hylla_search::vector_search` is
  called in PRODUCTION at `crates/hylla-mcp/src/tools/search.rs:498`.
- Finding 2 (`ingest.rs:456` never calls `.with_content_embedding`) — **REFUTED.** It does, at
  `crates/hylla-mcp/src/tools/ingest.rs:641`.
- Finding 3 (`audit.db` has ZERO production writers) — **PARTLY REFUTED.** `record_admission` has
  one: `hylla capability mint` (`crates/hylla-cli/src/cmd/capability.rs:77`) →
  `mint_and_record_root` (`crates/hylla-runtime/src/admission.rs:114`). The other write APIs are
  **[UNVERIFIED]**.
- Finding 4 (`hylla-runtime` has 0 reverse deps) — **PARTLY REFUTED.** `crates/hylla-cli/Cargo.toml:34`
  depends on it. The unreachability of the harness/workflow leg is **[UNVERIFIED]**.
- Finding 5 (prompt customization has no consumer) — **[UNVERIFIED]**, not re-derived.
The map is still useful as a map. Treat every row as a claim to re-derive, not as state.

**COUNTS IN THIS FILE HAVE DRIFTED AND SOME BLOCKS BELOW ARE STALE.**
`docs/consolidation/R4_STATE_AND_PLAN.md` names them individually — §0-START's pending chain was
wrong on five of nine cascade directories, and one block actively misdirected the next session about
an enforcement state. **Re-derive every count before acting on it**; the checker is the oracle:
`python3 -B .claude/skills/cascade/check_nodes.py <dir>`.

**CASCADE DIRECTORIES ARE NOW `NN-YYYY-MM-DD-<name>`**, index from `00` in creation order — see
`docs/cascades/FORMAT.md`. The `cascade` FIELD inside a record keeps the SHORT name. Old paths in
`docs/MVP_DECISIONS_LOG.md` are deliberately NOT rewritten: it is append-only, and some citations
quote commands that were actually executed.

**NODE RECORDS ARE NEVER DELETED.** Sixteen had been, across five cascades, including an entire
`demo-flag`. All are restored under `<cascade>/superseded/`, which the checker does not scan. A
superseded or split record MOVES there; it does not disappear, and it is never re-kinded to dodge a
rule.

**The PRE-DL-236 directories, problem counts from
`python3 -B .claude/skills/cascade/check_nodes.py <dir>`.** §0-START's CASCADE STATE block above
covers everything from `06` onward; these four are the legacy tail.

| directory | problems | state |
|---|---|---|
| `04-2026-08-24-doc-consol` | EMPTY | RETIRED — superseded by `docs/consolidation/`, see its README |
| `02-2026-08-09-demo-flag` | EMPTY | historical, records under `superseded/` |
| `00-2026-08-09-pdfcaps` | see CASCADE STATE | migrated; `PC-SEAL` exists |
| `03-2026-08-10-emb-batch` | see CASCADE STATE | migrated; `EB-SEAL` exists |
| `05-2026-08-24-tooling` | see CASCADE STATE | migrated; `TL-SEAL` exists. The 2 `failed` build nodes remain, correctly — `TL-B1`/`TL-B2` stay visible in position |
| `01-2026-08-09-t0-eviction` | see CASCADE STATE | migrated; `T0-SEAL` exists, and still part-built — see the T0 block |

**ALL FOUR ARE MIGRATED AND CARRY A SEAL. They do NOT all validate green — CASCADE STATE above is the
only count authority.** The caution that still applies to any cascade not yet migrated: they predated
DL-236, so they carried plan-QA twins with blockers and no seal node.
**Migrate before a cascade RESUMES, not before it is read.** Do not migrate speculatively — that is
real work on cascades nobody is running, and retrofitting a later rule onto a finished plan is how a
record stops matching what actually happened.
**`pdfcaps` was the exception worth taking early**, because it is the cascade DL-236's
unconditional-at-any-depth clause exists for — two levels deep, and under the old depth-3 rule it got
no whole-tree check at all. **Note the cost, which was real:** minting its seal turned
`check_nodes_test.py` red, because that suite builds its fixture from this very directory. `SE-B23`
owns the decoupling; the seal is correct and stays.

**Three rulings landed 2026-08-25/26 that change how work is planned:** DL-237 (plan-QA is
severity-gated and capped at two rounds) · DL-238 (QA lenses get an OS boundary instead of an
interpreter ban; **AMENDS DL-216**, whose hardening half survives) · METHODOLOGY §2.3 (**test scope
is a scheduling constraint** — two droplets may run concurrently only if their narrowest test
commands are disjoint).


**FOUR AUTHORITIES (DL-203). Nothing else is authoritative:** `SPEC.md` = NORMATIVE ·
`docs/MVP_DECISIONS_LOG.md` = RATIFIED INTENT (append-only, resolve by DL NUMBER) ·
`docs/HANDOFF.md` = CURRENT STATE (delete freely when stale) ·
`docs/CASCADE_METHODOLOGY.md` = PROCESS. `HYLLA.md` is the harness-loaded entry point and **does not
summarize rulings** — §1 is normative architecture and explicitly is NOT a status report.

**THE ONE RULE: a fact lives in exactly ONE file; every other mention is a LINK.** Grep-checkable.
There is NO separate resume, prompt, or brief file. If you are tempted to create one, this section is
the place the content belongs.

**RATIFIED INTENT LIVES IN `docs/MVP_DECISIONS_LOG.md` AND IT IS APPEND-ONLY.** It is the only
authority in this repo that has never rotted, because nothing edits it in place. **When SPEC and a DL
disagree, the DL WINS and SPEC is the defect.** Read `DL-217` … `DL-230` before acting:

- **DL-227** — the aggregate embedding batch budget is a DECLARED per-model value with a SHIPPED
  DEFAULT DEFINITION; never required, never compiled, and absence NEVER means unlimited. Closes
  `EB-FORK`.
- **DL-228** — T0 eviction: FK-1 = arm (c) `NodeId`-range predicate, UNION-of-arms, four arms
  exactly; FK-2 = arm (i) DECLARATION-DRIVEN. Closes `T0-FORK`. `T0-D1`/`T0-D2` MUST be re-planned.
- **DL-229** — DL-206 part 1 re-homes by moving the VALUE, not the READER: `hylla-config` stays sole
  env authority, `hylla-harness` stays env-free, `EnvVarName` gains a public validated constructor.
- **DL-230** — the 19 open units are re-derived AT PLAN TIME by the unit's own planner, never in a
  sweep; §3's unverified warning stays until each row is individually retired.

- **DL-234** — SUPERSEDES `DL-232`. Ingest REFUSES on GDD working rows; auto-clean REPEALED; the
  explicit override cleans INSIDE the candidate-apply transaction; band-mutation authority is the
  named gate `GATE-BAND-AUTHORITY`.
- **DL-235** — a QA twin is its target's SIBLING, never its child. Three relations kept separate:
  `parent` = tree shape · `blocked_by` = ordering · `target_id` = verification.
- **DL-236** — AMENDS `DL-235`. A plan-QA twin carries NO `blocked_by`; each cascade carries ONE
  `seal` confluence blocked by every plan-QA twin; every builder is blocked by the seal; closeout
  blocks on every build-QA TWIN. **ENFORCED** — every checker failure cites DL-236 by name. The
  droplets that implemented it are `SE-B1`/`SE-B2`/`SE-B3`; the earlier `GF-B3a/b/c` ids no longer
  exist (renamed, `06-2026-08-24-gate-fix/cascade.json`).

- **DL-217** — TWO ids on every node AND edge: a deterministic path id (navigable, shared across
  versions) plus a per-version UUID. Built NOWHERE today. Carries the `a.b`/`y.z` worked example
  verbatim — that example IS the justification; never compress it away.
- **DL-218** — user-configurable token limit + deterministic chunking, FE-reachable.
- **DL-219** — `version_start`/`version_end` hold `Snapshot` values; renamed `snapshot_*`. NOT DONE.
- **DL-220** — SPEC is REBUILT, not repaired, and is SELF-LIQUIDATING.
- **DL-221** — MVP GDD is git-tracked only; the non-git snapshot boundary is roadmap RM25.
- **DL-222** — enrichment metadata is FLAT INDEXED COLUMNS; the JSON blob is the defect.
- **DL-223** — over-cap CODE content SPLITS; vector-invisibility-by-spec is repealed.
- **DL-224** — AMENDS DL-222: the blob test is WHETHER HYLLA QUERIES the field, not who owns it.
  Queried ⇒ indexed column. Never queried ⇒ a blob is fine, whoever owns it.
- **DL-225** — a `DES-` block carries at most ONE status line: `*S:*`-prefixed, LAST line, stating
  only what exists and what does not, NEVER how the current code works. An `INV-` carries none.
- **DL-226** — AMENDS DL-220: an UNBUILT gate is a NAME plus the PROPERTY it must catch, one line,
  nothing more. No fixtures, no assertion mechanics. The assertion is designed when the gate is BUILT,
  against real code. Measured cause: four revisions drew six QA verdicts and nearly every blocking
  finding was a GATE — specifications for tests that have never executed cannot be verified, only
  argued with.

**THE RULE THAT DECIDES EVERY SPEC LINE (DL-220):** if a reader could learn it by reading the code, it
does NOT belong in SPEC. Only three kinds survive — cross-crate invariants (each with a falsifier AND a
named enforcing gate), design for what is not yet built (deleted when it ships), and research-backed
decisions where the code would mislead. Stable `INV-NNN` ids, never §-numbers, because §-numbering is
itself a rot source.

### VERIFY BEFORE YOU DELETE

**Check every section AND every inbound reference INCLUDING FROM CODE before deleting any file.** A
section duplicated in SPEC does not license deleting a file that also carries a dev ruling cited
from production bytes.

### ✅ THE GDD DATA-LOSS FORK IS RULED — `DL-234` supersedes `DL-232`

Ingest REFUSES on GDD working rows; auto-clean is REPEALED; the explicit override cleans INSIDE the
candidate-apply transaction. Band-mutation authority is the named gate `GATE-BAND-AUTHORITY`, per
DL-226 a NAME plus the PROPERTY and nothing more — five successive attempts to specify its mechanism
were each refuted on their mechanics.

**`T0-D1-b`'s scope still excludes the error type the ruling requires** (seal finding T0-1 below).
The refusal is stated consistently across every document that carries it: `SPEC.md:214` (INV-077),
`HYLLA.md:142`, `docs/PLATFORM_VISION.md:233`, `docs/MVP_EXECUTION_PLAN.md:253`,
`docs/DEFERRED.md:26`.

**READ `DL-234` BEFORE ANY T0 BUILD.** Its clause 2 (the conflict DTO) is currently unsatisfiable:
`working_row_count` returns only a count and all four user-callable ingest surfaces stringify the
error — MCP `internal_error(.., None)`, the FE devserver, Tauri, and the CLI's `anyhow`. `AF36`
(`docs/DEFERRED.md`) holds the post-TX1 cleanup-loss residual the ruling deliberately leaves open.

### 🔴 UNFIXED SEAL FINDINGS — the 2026-08-12 seal REFUTED both cascades on all four lanes

**BUILDERS HAVE SINCE DISPATCHED IN BOTH DIRECTORIES** — `EB-B3` in emb-batch, and `T0-D1-a`,
`T0-D1-b`, `T0-D1-d`, `T0-D1-W`, `T0-D2-a`, `T0-D2-K` in t0-eviction — so these findings grade plans
that partly shipped. Re-derive each against real bytes before treating it as open. Verdicts:
emb-batch proof `not supported` (2 BLOCKING,
8 MAJOR) · emb-batch Sol `refuted (10 VERIFIED)` · t0 proof `not supported` (1 BLOCKING, 4 MAJOR) ·
t0 Sol `refuted (5 VERIFIED)`. **These findings exist ONLY here — re-derive each before acting.**

**FIXED already (do not redo):** `EB-B4` partition-report clause appended · `EB` root acceptance
clause 2 corrected against DL-231 · 23 bad `context_block` anchors repointed · `check_nodes.py` now
RESOLVES `context_blocks[].ref` (whole-file by existence, line refs bounds-checked).

**STILL OPEN, emb-batch:**
- **EB-1 — CLOSED, and it was wrong on its own terms.** It named `common.rs:329` as a third
  production site; `rg 'GuardConfig|EmbedGuard' crates/hylla-cli/src/cmd/common.rs` exits 1 with
  ZERO matches, so no such site exists. Production sites are TWO, `content_runtime.rs:174` and
  `concepts.rs:909` — the `:908` above is off by one. Every test literal it listed as orphaned is
  now inside `EB-B4`'s declared `paths`, so no edit is unowned.
- **EB-2 — CLOSED.** `EB-B8` no longer asserts `prefilter.rs:312`; `prefilter.rs` was dropped from
  its paths and its acceptance names `:220`. The underlying observation stands and is worth keeping:
  `hylla-concept` has ZERO production `GuardConfig` constructions.
- **EB-3 (BLOCKING, Sol)** — three sibling pairs share `crates/hylla-config/src/models.rs` with NO
  direct `blocked_by`: `B1a↔B1c`, `B1a↔B1d`, `B1b↔B1d`. Transitive chaining is not the pairwise
  ordering §5.5 requires.
- **EB-4 (MAJOR)** — DL-231's own falsifiable has no acceptance clause anywhere: nothing asserts
  `resolve_optional_embedding_dim` still returns `Ok(None)` after the defaults asset ships.
- **EB-5 (MAJOR)** — `EB-B9` will create a FOURTH cascade the definition never reaches
  (`hylla-mcp/src/tools/ingest.rs`); no node owns its defaults layer.
- **EB-6 (MAJOR)** — `EB-B6`'s objective still instructs minting the `ContentRuntimeError` variant its
  own corrected acceptance forbids. A builder reads the objective.
- **EB-7 (MAJOR)** — `EB-B1` and BOTH its plan-QA twins are scoped to SIX children; SEVEN exist
  (`EB-B1g` would close unverified).
- **EB-8 (now MINOR, telemetry only)** — sizing DRIFT per Sol: `EB-B2` ≥6 symbols (claims 2),
  `EB-B5` ≥3 (claims 1). Under DL-241 a count is not a failure; the DRIFT between claimed and
  measured still is, because an unreliable declaration is what makes the telemetry worthless. Correct
  the numbers; do not split on them.
- **EB-9** — `EB-B2` still carries a DL-227-violating clause; mechanically blocked today, becomes
  dispatchable the instant `EB-R1` returns YES. `EB-C1.blocked_by` contains it, so the retire arm
  would dangle an id.

**STILL OPEN, t0-eviction:**
- **T0-1 (BLOCKING)** — DL-232's ruled user-visible outcome is delivered by NO child. `CasDrift`
  (`hylla-storage-libsql/src/lib.rs:513`) is generic, carries no path and no remedy;
  `T0-D1-b.paths` excludes the error type, and its sizing prices it at zero. Interacts with the
  ruling owed above.
- **T0-2 (MAJOR, and the LOC half is now void)** — `T0-D1-c`: the 70-prod-LOC overrun is no longer a
  finding (DL-241); past the old figures the planner owes a written reviewability argument instead,
  and that argument is what plan-QA attacks. What SURVIVES and still blocks: `sizing.prod_files=1`
  while `paths` lists 2 — a declaration disagreeing with itself — and acceptance #4 requires a
  `hylla-ingest` file absent from `paths`, so the droplet cannot be built where it says it will be.
  `hylla-test-support` does not depend on `hylla-ingest` (`Cargo.toml:11-21`), which is why the
  ingest-side test it demands is impossible in the crate it names.
- **T0-3 (MAJOR)** — DL-233's mandated `fixture_sites` statement appears in NO droplet. ~35 test
  construction sites churn; `hylla-mcp/src/tools/skill.rs:1759` is in no node's `paths`, so
  `cargo nextest run -p hylla-mcp` will not compile after `T0-D2-c`.
- **T0-4 (MINOR)** — `T0-D2` aggregate arithmetic wrong (test_loc 700 not 640; 10 unique paths not
  11); parents' `unknowns[]` still say "may not be built until the ruling exists" though it exists.

### PENDING WORK, in order — REWRITTEN 2026-08-24 (third rewrite this day)

> **NOT INDEPENDENTLY LENSED.** Verified by the orchestrator against real bytes and real `git`/`gh`
> state; `HYLLA.md` §5's adversarial pass over orchestrator doc output was NOT run. §11.3:
> verified-by-author inherits none of the confidence of an independent check. Re-derive every `file:line`.

**`gate-fix` — 23 node records, 16 `complete`, 7 `pending`** (re-derive:
`grep -h '"status"' docs/cascades/06-2026-08-24-gate-fix/*.json | sort | uniq -c`). It shipped
`.claude/hooks/subagent_gate.py` and its suite. **Rust and TS HAVE landed since `84c1a34a`** —
`git diff --name-only 84c1a34a..HEAD | grep -cE '\.(rs|ts|tsx)$'` = 92 — so the §2.1 gate is OWED on
the combined tree and is not waived by this cascade.

**`seal-enforce` WAS SPLIT IN TWO on 2026-08-24, dev-ruled, after THREE consecutive refuted rounds
grew it 27 → 29 → 32 nodes.** The growth was ADJACENT UNOWNED SCOPE, not churn. `SE-B1`/`SE-B2` took
zero findings in round 3, so the checker half ships first.

**1. `seal-enforce` — 110 nodes, CHECKER RULES ONLY (`check_nodes.py`). SEVEN plan-QA rounds, all
refuted on both lenses; round 8 owed.** Chain: `SE-SEAL` → `SE-B1` (plan-QA blocker becomes a
PROHIBITION; DL-235 parent invariant; blocker RETAINED for the build phase) → `SE-B2` (seal by
`structural_type: confluence` AND `kind: seal`, exactly one per root incl. build-less, idempotent
fixture synthesis) → `SE-B3` (transitive reachability; the Kahn pass is destructive and cannot be
reused) → `SE-B3a` (closeout coverage) → `SE-B4` (`PROSE_REF`) → `SE-P1` (probe) → `SE-C1`.
**TARGET: gate-fix, seal-enforce, seal-migrate and toolgate GREEN. NONE of the four is green today —
CASCADE STATE above carries the counts.** The RED elsewhere is the WORKLIST, not a regression; no
directory may be edited to silence it outside `seal-migrate`.

**2. `seal-migrate` — 29 nodes, the writer + the documents + the five-directory migration; count in CASCADE STATE.** Chain:
`SM-SEAL` → {`SM-B1a` → `SM-B1c` → `SM-P1a` → its twins  ‖  `SM-G1`} → `SM-B1b` → {`SM-P1b`, `SM-B2`} → `SM-B3` → `SM-P2` → `SM-C1`. **The `SM-B1a` branch is the AHEAD-OF-GATE one and it runs to COMPLETION without touching `SM-G1`** — round 7 found an earlier shape broke the cycle for dispatch only.
**`SM-B1a` AND `SM-P1a` SIT AHEAD OF `SM-G1` DELIBERATELY — do not "tidy" them behind it.** `SM-G1`
requires `seal-enforce` COMPLETE; `SM-B1a` is the recovery for a DEADLOCKED `seal-enforce`; gating it
behind the gate made the recovery unreachable from the state that needs it. Round 7 found the first
fix broke the cycle for DISPATCH but not COMPLETION, because `SM-B1a`'s twins ran through a probe that
was still behind the gate — hence the `SM-P1a`/`SM-P1b` split.
**HARD ORDERING, SCOPED:** `seal-enforce` must close before the MIGRATION builders (`SM-B1b`, `SM-B2`,
`SM-B3`) run. `blocked_by` resolves within ONE directory, so `SM-G1` carries this as a node rather
than as a paragraph.

**3. `tooling` — 30 nodes. `TL-B1` and `TL-B2` are both SUPERSEDED on disk.** `TL-B1`'s replacement is
owed and must be planned against the POST-fix gate. **The thesis got SHARPER: `GF-B2` ADDED a second
compiled constant (`KNOWN_UNCONFINED_AGENTS`), so the gate now hardcodes TWO policies where
`HYLLA.md` §1 permits zero.** Falsifier unchanged: a control persona declaring a non-`docs/cascades`
root AND multiple roots, changing behaviour with zero code edits.

**4. `doc-consol` — RETIRED, zero node records on disk; superseded by `docs/consolidation/`.** 23 files, 15 lanes. The dev's
original ask. Deliverable unchanged: **a numbered list, one line per claim, `file:line` + one status
token, EVERY row carrying a disposition slot.** Duplicate detection rests on `DC-C1`'s all-pairs
pair-ledger, never on `dup_key` collision. Owed-unit-2 is STILL OPEN — `GF-B2` lists `cas_research`,
`cas_probe`, `cas_audit`, `cas_closeout`, `cas_retro` as known-**UN**confined, deliberately.

**5. THEN** the audit-to-node join, extraction fixtures, graph-staleness handling.

**NEW CASCADE `21-2026-08-31-run-assembly` (RA).** `18-2026-08-29-d25` already owns most of the
assembly brief; RA plans ONLY the unowned delta. **The engine is NOT unbuilt:**
`crates/hylla-workflow/examples/kanban_demo.rs:214-237` drives REAL `Engine::run`s against a real
settings.db, and the kanban READ path is complete — `app/src/features/kanban/`, the Tauri command
`hylla_workflow_events` (`app/src-tauri/src/lib.rs:303`), and the devserver's `GET /workflow_events`
(`crates/hylla-fe-api/src/bin/devserver.rs:389,:417-422`). **The gap is a PRODUCTION ASSEMBLY SITE:**
`run` now ships `with_resolved_api_key`, which resolves the profile's DECLARED `api.key_env_var` onto a
LOCAL CLONE at spawn time — but **NOTHING IN PRODUCTION CALLS IT, and the gap is an ASSEMBLY gap rather
than a WIRING one (DL-283).** Re-derived: `AgentRoute` is CONSTRUCTED NOWHERE in production,
`Engine::new` and `routes::to_harness_profile` have zero production callers, and none of
`WorkflowAgentSpawner` / `SpawnEngine` / `prepare_with_credentials` appears under `hylla-cli`,
`hylla-mcp` or `app/src-tauri`. `hylla workflow run` stops at a definition lookup BY DESIGN — its own
module doc says engine assembly lives in `hylla-runtime`, and that assembly has never been written. So
there is nothing to wire the resolver INTO; four seams are owed, and `D25-N2d` must land first because
it changes the assembly signature.
**6. THEN** seal findings EB-1…EB-9 / T0-1…T0-4 · `emb-batch` · `t0-eviction` · chunking · identity ·
id drift · vector reads.

### THE DEADLOCK — a composed defect latent in EVERY cascade, and it FIRED

**`node.py:27` makes `failed` TERMINAL · `:125-126` makes `outcome` WRITE-ONCE · `:105-109` requires a
sealing outcome before `complete` · DL-236 makes the seal `blocked_by` its plan-QA twins.** Compose
those four and **ONE refuting plan-QA round permanently seals a cascade shut.**
**THE WRITER ITSELF INSTRUCTS THE DEADLOCKING ACTION.** `node.py:108-109` dies with *"a QA node may only be `complete` with a SEALING verdict — a refuting lens is `failed` (DL-212). Use `outcome` first"*. So the tool TELLS the orchestrator to write `failed`, and `failed` is terminal. Planner trap 4 did not invent that rule — it transcribed the error message. Any fix MUST change this text too, or the next orchestrator is instructed into the same trap.
**IT FIRED on 2026-08-24:** `seal-enforce`'s twins were written `failed` in round 2 and **rounds 3, 4
and 5 all ran against a structurally dead plan** before round 5's proof lens noticed. Recovered by
DIRECT RECORD WRITE in `f352612c`, which is why `grep '"status": "failed"'` finds no QA node today —
**verify this against git history, never against current bytes.**
**THE OBVIOUS FIX IS INSUFFICIENT** — both round-6 lenses found it independently: a bare
`failed → pending` transition still hits the write-once `outcome` guard on the second round.
`SM-B1a` now requires BOTH arms plus an executed legacy-recovery case that archives the old outcome
into `comments[]` before clearing it.
**CONVENTION, from `gate-fix`:** intermediate refutations live in `comments[]` with status staying
`pending`; `complete` only on the passing round. Until `SM-B1a` lands this is orchestrator discipline
alone — **do NOT write `failed` to a plan-QA twin.**

### DL-236 PART 3 — RULED, after the orchestrator got it wrong TWICE

**`MVP_DECISIONS_LOG.md:8223-8224` is a UNIVERSAL:** *"closeout is `blocked_by` every build-QA twin,
not merely the build targets — otherwise closeout races the QA it depends on."* **The rationale clause
is dispositive** — a closeout waiting only on twins of builds it NAMES still races the QA of every
build it does not name. **The `:8237-8238` falsifier is ONE of five sufficient examples, NOT the
rule's definition.** Treating it as the definition produced a false owed-count of 14, then 24; the
ratified reading gives **50**.
**KEYED ON `kind: "closeout"`**, not on any confluence — `CASCADE_METHODOLOGY.md:320-321` lists
`audit` and `closeout` as DISTINCT kinds, so widening is an unratified strengthening.
**THE DIRECT BUILD EDGE IS PERMITTED** — twins are required IN ADDITION, never INSTEAD OF.
**OWED, ROUTED, NOT CLOSED:** `pdfcaps/PC-C1` is a `kind: audit` CONFLUENCE blocking five builds, so a
cascade can serve the closeout role with an `audit` node and escape the rule. Extending to audit
confluences needs its OWN dated ruling. (`doc-consol/DC-C1` is the same kind but holds zero builds, so
it launders nothing.)
**MIGRATION ARITHMETIC, re-derived:** emb-batch 15 builds → 30 twins; t0-eviction 10 → 20; tooling 8
builds with all 16 twins already present → REWIRE ONLY; pdfcaps and doc-consol hold no `kind:
closeout` → zero. **TOTAL 50 NEW RECORDS**, plus 5 seals and 16 plan-QA de-blockerings.
### OWED BY `gate-fix`, routed not closed

1. **`AF37` now runs (a)–(k) — ELEVEN residuals, all OPEN.** Three are new this session and two were
   found in the FINAL review. **(i)** a `deny()` inside the exception handler that itself raises escapes
   `main()`, exits non-zero, is non-blocking, and therefore ALLOWS. **(j)** the `.json` node-record
   exclusion is LEXICAL while containment is RESOLVED, so a pre-existing symlink aliasing a record
   defeats it in two individually-allowed segments. **(k)** — orchestrator-reproduced — `_confined`
   resolves a RELATIVE target against `REPO_ROOT` while the shell runs wherever it runs: `cat >
   docs/cascades/x` from a cwd of `<repo>/crates` is ALLOWED and lands OUTSIDE the write root, **with no
   `cd`**, so (e) does not cover it. **(k) is why (f) may NOT be described as scoped to
   `_is_validator_run` alone** — that over-narrow wording was written by the orchestrator and is retracted.
2. **The denial text names a class it should not.** An unrecognised `cas_*` is told "Planner and QA
   personas may write ONLY under docs/cascades/" — a class it is not in, pointing it at the wrong rule.
   Verified live with a `cas_unknown_new` payload.
3. **A confined-tier canary re-run at HEAD.** `FORMAT.md:222` mandates a re-run after ANY gate
   change; `GF-P1`'s 81/81 predates the final fix. Materially cosmetic per both lenses, literally owed.
4. **`FORMAT.md:208` says "40 cases"; the real count is 588** (`python3 -B .claude/hooks/subagent_gate_test.py`). Owned by `seal-migrate/SM-B2` (`SE-B5` was renamed in the split), which
   correctly mandates a RE-COUNT rather than a copied number.

### PLANNER TRAPS MEASURED — read before writing any node record

1. **Count CHANGED symbols, not just NEW ones** — and RECORD the count; it is telemetry and vetoes
   nothing (DL-241). What decides decomposition is whether ONE observable serves every acceptance
   clause. A clause carrying its own falsifier is a second oracle and splits.
2. **Editing a file invalidates anchors captured before the edit.** The checker bounds-checks against
   EOF and never compares content to label, so GREEN proves nothing here.
3. **Never assert a defect mechanism you have not traced to its fix.** Measured: a droplet prescribed
   widening `PROSE_REF`'s character class; **executed comparison proved that a NO-OP** — the blocker is
   the `\b` anchor, which cannot match between a backtick and a dot.
4. **A refuting QA lens must never be `complete` — but do NOT write `failed` either.** `failed` is TERMINAL (`node.py:27`), and writing it to a plan-QA twin permanently seals the cascade shut. **Record the refutation in `comments[]` and leave `status: pending`**; `complete` only on the round that passes. The tools currently INSTRUCT the wrong action at six sites — `SM-B1c` and `SE-B4a` correct them. Until those land this is discipline only. And **do not invent verdict tokens** —
   `check_nodes.py` rejects any verdict outside the sealing set, which is how it caught
   `supported-with-minor`.
5. **A correction inherits NONE of the confidence of the finding it fixes.** A round-3 lens asserted
   `FORMAT.md:85` was the seams-bullet tail; `:85` BEGINS the `parent` bullet. Propagated into five
   records before the cross-family lens caught it.
6. **Re-derive any consequence you assert about ANOTHER record.** The `doc-consol` owed-unit note
   claimed `GF-B2` confines five personas; it enumerates those same five as UNCONFINED. Exactly
   inverted, and it left the obligation zero-owned while reading as closed.
7. **A node cannot be `complete` without its own build-QA twins (DL-213)** — including a CASCADE ROOT.
   The checker caught the orchestrator closing `gate-fix` straight from its closeout node.

### THE SELF-DEFEAT CLASS — a gate that confines the personas who must verify it

**This is the session's main structural result and it generalizes past this gate.**
**(a)** A draft `GF-B2` confining every unrecognised type would have confined `cas_probe` — and the gate
refuses confined personas every interpreter, while `GF-P1` IS EXECUTED BY `cas_probe`.
**(b) The load-bearing one:** `cas_rs_qa_*` are themselves confined, so build-QA twins **cannot execute
the suite they must verify**. Both proof lenses hit the refusal in their own transcripts and reported
it. **Every "demonstrated RED" acceptance clause in this repo silently depended on that** until `GF-P1`
was ordered UPSTREAM of the twins to produce executed evidence.
**(c)** `SE-B4` cannot state its own defect using real example paths, because `PROSE_REF` cannot tell an
illustration from a claim.
**CONSEQUENCE FOR EVERY FUTURE CASCADE:** the fifth defect and the eleventh residual were BOTH found
only by fault injection from the cross-family lens. Proof lenses that cannot execute are reading, not
testing. Order a probe upstream of any twin whose acceptance demands executed output.

### RULINGS

`DL-234` GDD refusal, supersedes DL-232 · `DL-235` QA twins are SIBLINGS · `DL-236` AMENDS DL-235 —
twins carry NO blocker, the seal becomes a NODE. `AF36` post-TX1 cleanup-loss · `AF37` write-gate
residuals (a)–(k). **The node-record exemption from DL-143's prod-file cap is MOOT — DL-241 repealed
the cap itself, so there is nothing left to be exempt from. `gate-fix` was SPLIT from `seal-enforce`
after four refuted rounds.**

**`DL-236` IS ENFORCED.** `check_nodes.py` requires that a plan-QA twin carry NO blocker, and that each
cascade hold exactly one seal node. Counts live in §0-START's CASCADE STATE block and nowhere else;
re-derive with `python3 -B .claude/skills/cascade/check_nodes.py <dir>`.

**PUSH STATE lives in §0-START's push block, and nowhere else.** A count read without fetching is a
stale ref. Push is standing-authorized behind a passing §2.1 gate (HYLLA.md §6).

**THE DELETION BAR — unchanged, and the reason `doc-consol` inventories before it folds.**
**⚠ GIT-TRACKED IS NOT A SUFFICIENT BAR.** Every candidate is already tracked, so tracking proves
nothing. Check EVERY section AND every inbound reference **including from CODE and from `.claude/`** —
skills AND agents AND hooks. `ENRICHMENT_PARALLELISM.md` was deleted on a partial check and restored
from git; separately the `/cascade` skill pointed at two dead sections for a day because a grep covered
`docs/` but not `skills/`. **Fold FIRST, delete SECOND.**
**PROTECTED:** `docs/MVP_DECISIONS_LOG.md` (append-only) · `docs/PLATFORM_VISION.md:200-204`.
**`docs/cascades/` node records and `.claude/` are NOT consolidation targets** — working machinery for
logging, audit and agent-to-agent handoff (dev-directed 2026-08-23). `docs/cascades/FORMAT.md` IS in the
corpus. The five legacy `docs/cascades/*.md` node tables stay LEGACY-IN-PLACE, converted only when next
touched, never in a sweep.
**AN UNACCOUNTED CORPUS CANDIDATE, dev-parked:** `crates/hylla-harness/tests/fixtures/PROVENANCE.md` is
tracked and in NEITHER `CORPUS_MANIFEST.md`'s 23-file IN table NOR its 10-row OUT table. Real
enumeration is **34**, not 33 — which `doc-consol` `acceptance[0]` calls a FAIL. Root cause: that clause
requires the count be reproducible from **the manifest's own enumeration command, and the manifest
carries none.** Authored, not derived.

### `emb-batch` — the aggregate-budget defect

`EB-SEAL.json` exists; problem count in CASCADE STATE.
`docs/cascades/03-2026-08-10-emb-batch/` holds **140 node records** — `EB` root, the `EB-B*` build
lane (`B1`…`B13` plus the `B1a`–`B1h`, `B3a`, `B4b`/`B4c` sub-splits and `EB-CONF-GREEN`), `EB-C1`
closeout, `EB-FORK` human-verify, probes `EB-P1`/`EB-P2`, research `EB-R1`…`EB-R5`, plus their QA
twins. Re-derive the inventory with `ls`, never from this line.
**`EB-FORK` is `complete` — the developer ruling landed and the build lane is open.**

**What is BYTE-VERIFIED:** `hylla-ingest/src/pipeline.rs:1223-1224` collects EVERY prepared input
into ONE `Vec` and hands it to `hylla_llm::guard_embed` at `:1225`. The pre-flight partition
(`hylla-llm/src/guard.rs:129-141`) is PER-ITEM; the AGGREGATE per-request bound IS enforced, at
`guard.rs:160` via `plan_batches(&counts, config.batch)`, reading
`config.batch.max_batch_tokens` at `:165`. Both sit above the `#[cfg(test)]` boundary at `:343`.

**EB-P1 IS EXECUTED — the fork is DECIDED. Evidence: `docs/evidence/EB_P1_CAPTURE.txt` (71,723 B,
verbatim), run at `698706e5` against the real declared OpenRouter route.**

**RULED BY MEASUREMENT: the defect is (a) CORRECTNESS — batch-fatal, NOT waste.**

**Q1 = FALSE. The provider 400 is NOT classified as a length error**, so `embed_bisect` never fires.
Captured body: `{"error":{"message":"HTTP 400: {… \"message\": \"Requested 8359489 tokens, max
300000 tokens per request\", \"type\": \"max_tokens_per_request\", … \"code\":
\"max_tokens_per_request\"}","code":400}}`. It misses for TWO independent measured reasons:
1. **The envelope parse FAILS** — the outer `"code":400` is a JSON *integer* while
   `ProviderErrorBody.code` is `Option<String>` (`guard.rs:289`), giving `invalid type: integer
   400, expected a string`. So `LENGTH_CODES` (`guard.rs:297`, sole entry
   `"context_length_exceeded"`) is NEVER consulted — and the real code `"max_tokens_per_request"`
   is buried inside the message string anyway.
2. **The raw-body fallback scan misses all five markers** in `marks_input_length`
   (`guard.rs:304`). No overlap with `max_tokens_per_request`.
Corroborated by telemetry, not just replica: **188 `basis="preflight"` warnings, ZERO
`basis="provider_isolated"`** ⇒ one request, immediate batch-fatal at `guard.rs:270`.

**Q2 = HARD-FAIL, ZERO MUTATION.** Read through real libsql: `nodes`, `edges`, `artifacts`,
`ingest_checkpoints` all 0; `count(node_id) from node_embeddings` = 0 and enumeration = 0 rows
(`count(*)` correctly NOT used, DL-192). **No `artifacts` row exists at all**, so there is no HEAD
snapshot and nothing published — no surface to name. **DL-161 is therefore NOT violated on the CLI
path; it fails loud, as designed.** Control run (same config/route, `crates/hylla-skill`) exited 0
with 1458 nodes / 525 edges / **494** enumerated embedding rows, proving route, key, dim and guard
are all valid and the 400 is attributable to aggregate request size ALONE.

**⚠ THE 330,808 FIGURE DOES NOT REPRODUCE AND IS RETIRED. Measured: `Requested 8359489 tokens, max
300000 tokens per request`** — 28× over, not 1.1×. The `300000` provider limit reproduces exactly;
the requested figure is CORPUS-DEPENDENT (this run ingested the whole `main/` worktree), so quote it
only with its corpus scope.

**FIX DIRECTION FORCED BY THIS:** the aggregate bound must be DECLARABLE and enforced PRE-FLIGHT.
**Widening `LENGTH_CODES`/markers alone would be wrong** — it would convert a hard fail into
O(log n) bisect waste AND mis-attribute an aggregate fault to per-item `TooLong`.
**THE AGGREGATE PLANNER IS WIRED** — `hylla-llm/src/batch.rs` reached through `guard.rs:160`. The
pipeline hands `guard_embed` one `Vec` (`pipeline.rs:1223-1225`) and the planner partitions it.

**STILL UNMEASURED (do not infer):** the MCP surface (`hylla-mcp/src/tools/ingest.rs:457`) was NOT
exercised, so whether IT publishes vector-less is unknown · `resolve_embed_content_dim`'s `Ok(None)`
path was not exercised BY THAT PROBE, though it is unit-covered at `hylla-cli/src/cmd/common.rs:464`
("absence is not an error") · request COUNT was measured only indirectly (warning classes + a single ~52 s
gap), with no HTTP-level capture · behaviour just over the 300,000 boundary was not probed.

**CLI DRIFT FOUND:** the surface is `hylla ingest repo <path>`, NOT `hylla ingest <path>` — the bare
form exits 2 with `unrecognized subcommand`. `IngestArgs` sits under an `ingest repo` subcommand
(`hylla-cli/src/cmd/ingest.rs:58`, `IngestArgs` at `:141`).

### MEASURED CODE DEFECTS — all byte-verified 2026-08-10, none fixed

- **The FE "Max input tokens" control is INERT.** It validates and persists to settings.db; the only
  bridge into the config cascade is `AlgoModelSetting::to_layer_pairs`, which has ZERO PRODUCTION
  CALLERS. A user sets it, gets no error, nothing changes.
- **`fallback_policy = "split"` FAILS THE INGEST** (`hylla-ingest/src/embedding.rs:847`
  `SplitDeferred`). Only `reject` is reachable, and reject leaves the node with no vector.
- **`split_prose` (`hylla-doc/src/split.rs:86`) has ZERO callers**; its own docstring falsely claims
  ingest consumes it today.
- **`resolve_content_embedding_runtime` has exactly ONE definition**
  (`hylla-ingest/src/content_runtime.rs:305`): typed `ContentRuntimeError`,
  `corpus_dim: &Resolved<NonZeroU32>` REQUIRED so it can never answer "no runtime". Every host calls
  it against the SAME cascade the corpus width came from — `hylla ingest`
  (`hylla-cli/src/cmd/ingest.rs:274`), `hylla serve` (`cmd/serve.rs:145`), the devserver
  (`hylla-fe-api/src/bin/devserver.rs:507`) and Tauri (`app/src-tauri/src/hylla.rs:325`).
  `LiveFeApi` receives an already-resolved runtime and does not resolve one; the single occurrence
  in `hylla-fe-api/src/api.rs` is at `:1892`, past that crate's `#[cfg(test)]` boundary at `:593`. Absence is a MATCH AT THE CALL SITE
  (`ingest.rs:272-279`), not a resolver shape: `serve` refuses a widthless corpus outright because a
  long-lived server must hold a runtime for every FUTURE ingest, while a one-shot ingest defers to
  the pipeline's eligible-node-count reject (`IngestError::MissingEmbeddingDeclaration`) as the
  single enforcement point — refusing at the CLI would reject the contentless ingest DL-161
  explicitly permits.
- **A UNIVERSAL CLI EMBEDDING REJECT IS AN OPEN FORK — do not build either half until it is ruled.**
  The evidence below argues it is not required; the ruling request lives in the D2.5 block and is the
  single place this question is decided. DL-161 binds every
  surface that PUBLISHES ELIGIBLE CONTENT, and enforcement sits at the eligible-content oracle —
  `pipeline.rs:1126-1128` `MissingEmbeddingDeclaration`, executed-proof-locked at `pipeline.rs:2637`
  (reject) and `:2677` (contentless publishes) — plus `serve`'s own pre-serve refusal
  (`serve.rs:141-143`). `skill` (`skill.rs:196`) is read-only over `GraphSource` and publishes
  nothing. `retraction` (`retraction.rs:298`) mints only `external.RetractionNotice` with
  `locator: None, content: None` (`retraction/apply.rs:716-729`), which
  `NodeCore::embedding_eligibility` (`node.rs:490-506`) classes `Ineligible(NoContent)`; its veracity
  leg advances existing rows without closing their embedding windows, since those close only on
  RETIREMENT (`vector.rs:623`) and `guard_veracity_batch` (`apply.rs:999-1003`) rejects any eviction
  in the batch. **`resolve_embed_content_dim`'s `Ok(None)` is LOAD-BEARING, not a gap:** failing
  there would reject the contentless ingest DL-161 explicitly permits and would relocate enforcement
  to a startup oracle that cannot see content. `skill` and `retraction` open through the same
  `open_corpus_with_cascade` path as everything else — there is no second, laxer opener.
- **`review_due` has ZERO production writers** — nothing ever marks a summary stale, so the
  accumulating-summary model of DL-217 has no implementation on any path. GDD edit carries the
  pre-edit summary forward (`reingest.rs` `existing.clone()`); full ingest wipes every summary to NULL.
- **DL-217's SECOND ID IS PLANNED NOWHERE.** A case-insensitive `uuid` grep over
  `crates/hylla-model/src` and `crates/hylla-storage/src` returns **ZERO**: the per-version UUID that
  must sit beside the path-derived id on every node AND every edge does not exist, and no cascade
  owns it. Sequenced out of `14-2026-08-28-temporal-proof` deliberately — **sequenced out is not
  repealed.**
- **Edges never close on an endpoint version change** — `close_incident_edges` is gated on file
  eviction only.
- **Id drift is ONE shared mechanism**, the slot registry — not scattered bugs. Two kinds can carry an
  id/name contradiction (`code.<kind>`, `doc.Section`); `doc.rs` is the weaker consumer with no
  content-match pass. `ChangeSet::validate` never cross-references edge endpoints against nodes, so
  dangling edge targets are permitted BY CONSTRUCTION.
- **Only `cl100k_base` is wired** — `o200k_base` (every current GPT-4o/5/o-series model) returns
  `UnknownTokenizer`. Fail-loud, but a hard capability ceiling.

**STILL DEFERRED, not ruled:** relocating `PLATFORM_VISION.md`'s rulings.

### DOCUMENT SUPPORT — measured, and narrower than the docs imply

- **`.docx` is NOT supported.** `crates/hylla-ingest/src/router.rs:6` says "docx/ipynb later".
- **`.epub` is ROUTED with NO LOADER — a live trap.** `router.rs:22`'s `DOC_ONLY_EXTENSIONS` sends it
  to the doc pipeline; the only `DocLoader` in the tree is `PdfiumDocLoader`.
- **THE GUI SKIPS EVERY PDF.** `crates/hylla-fe-api/src/api.rs:555` drives `code_only_pipeline`, so
  devserver and Tauri never bind a doc loader. PDF is bound ONLY in the CLI
  (`crates/hylla-cli/src/cmd/ingest.rs:258`) and in MCP ingest
  (`crates/hylla-mcp/src/tools/ingest.rs:640`).
- **A pure-Rust epub path is feasible:** `rbook` (Apache-2.0) + `zip` + `quick-xml`, ~+0.7 MiB, zero
  GPL. **The crate literally named `epub` is GPL-3.0 and must be avoided.**
- **"EXPORT EVERY IMAGE OBJECT" IS MEASURED WRONG FOR FIGURES** — one fixture yielded 407 objects,
  all 1x1 px; another yielded 1 across 27 pages. Figures need bounds clustering plus a clip render.
- **markitdown has ZERO epub support.** Adopt only as a user-declared external converter for the long
  tail, never a shipped dependency.
- **Firecrawl:** server is AGPL-3.0, SDKs are MIT including the Rust crate 2.17.0. It drives a
  Playwright pool that EXECUTES REMOTE JS — a DL-1 trust-boundary conflict. Adopt only as a
  user-declared option for URL/DOI ingest, never a local parser. **Hylla has NO web-ingest surface at
  all today.**

**The `MVP_EXECUTION_PLAN.md` deletion is dev-approved and blocked on the fold — PENDING WORK item 2
is the single home for that list.**

### THE GDD SUMMARY MODEL — INTENT vs REALITY, verified 2026-08-29

The developer described the intended GDD enrichment model. **Every one of its five claims is
CONTRADICTED or ABSENT in the shipped binary.** Verified against real bytes with one executed test;
the lens declared itself the Opus FALLBACK rather than Sol, so a cross-family pass is still owed.

| claim | status | evidence |
|---|---|---|
| GDD works on a TEMP COPIED artifact/branch, later collapsed to the real one | **CONTRADICTED** | `hylla-mcp/src/tools/gdd.rs:4257` uses `ArtifactRef::new(&params.artifact_id, &params.branch)` — the live pair. The only "collapse" is a SNAPSHOT-BAND promote (`snapshot.rs:113-133`), same artifact, same branch |
| GDD accepts a FRESH AGENT summary for edited blocks | **CONTRADICTED** | `hylla-gdd/src/reingest.rs:248` `existing.clone()`; module doc `:20-24` says an edit's structural re-ingest "must never fire the LLM summary/embedding/concept-extraction pipeline … this module has no seam that could even touch it". Test `:1484-1497` PASSES |
| the summarising agent is NEVER the builder | **RULED by DL-243; UNENFORCEABLE IN THE BINARY** | the ruling now exists — it did not when this row was first written, which is why the rest of the row still reads as a gap. Enforcement needs a SCHEMA change BEFORE it needs a policy check: `SummarySubmission` is `{node_id, enrichment}` (`hylla-enrich/src/handlers/submit.rs:59-68`) and carries NO agent identity, so the boundary cannot tell two authors apart at all; `Enrichment.algo_provenance` (`hylla-model/src/enrichment.rs:57`) is a free-form caller-supplied string taken as given and is NOT an identity — a conformance claim resting on its contents would be false |
| embeddings on GDD summaries, optional, in-session | **ABSENT** | every `embed` hit under `hylla-gdd/src` is an `embedding_rejected: false` literal carried forward. No vector is generated anywhere on the GDD path |
| post-commit ingest cascades staleness upward | **PLANNED, ZERO IN THE BINARY** | `review_due` has NO production writer setting `true`; every production site writes `false`. `SPEC.md:139-140` states INV-217 and says the writer and index do not exist |

**THE TWO THAT ARE ACTIVE DEFECTS, not merely gaps:**

1. **GDD leaves a summary describing bytes that no longer exist, marked NOT DUE FOR REVIEW.** After an
   edit, `reingest_node` carries the pre-edit `enrichment` forward with `review_due == false`, so the
   ready feed will never re-offer that node. **Worse than a missing summary**, because a missing one is
   visibly missing and this one lies. A second, independent blocker sits behind it: the enrichment MCP
   surface cannot even SEE working-band rows (`hylla-mcp/src/tools/enrich.rs:521`, locked by
   `context_working_row_never_surfaces` `:1916` and `ready_working_row_never_surfaces` `:2049`), so an
   in-session agent could not fetch grounding context for its own edit if it tried.
2. **A full ingest after a GDD commit DESTROYS every summary rather than cascading.** Ingest writes
   through plain `Storage::apply` (`apply.rs:108`), which does NOT call `graft_open_carryforward` —
   that graft is wired ONLY to `apply_cas` (`apply.rs:204`, impl `:2060`). Every node gets a new
   `version_start` with a NULL summary at HEAD. `TP-2-C.json:8-9` names it: "churn, not cascade".

**WHAT `hylla_gdd_commit` ACTUALLY DOES:** trust gate → hash re-verify → git commit →
`promote_working`. No re-ingest, no cascade, no embedding. `rg "run_ingest|IngestPipeline"` over
`hylla-mcp/src/tools/gdd.rs` returns ZERO.

**THE ISOLATION INTENT MAY ALREADY BE MET BY A DIFFERENT MECHANISM — do not "fix" this by adding a
copy before ruling on it.** There is no temp artifact, but the WORKING SNAPSHOT BAND is real
isolation: working rows are scaled `N*SCALE+seq` and are separate from the committed band, promotion
is one atomic re-stamp, and abandon deletes the working residue. If the safety property wanted was
"an in-progress edit cannot corrupt the committed graph", that property EXISTS — it is just not
spelled as a copy. If the property wanted is something a band cannot give, that needs a dated ruling.

**SEQUENCING:** the planned repairs are `TP-2-A-8` (the writer that walks and marks), `TP-2-A-10`
(the ready feed re-offers a stale node), `TP-2-A-8f` (carry the declared frontier into the three
hosts) and `TP-2-C` (stop the wipe). ALL PENDING, all behind `TP-SEAL`, which is DOWN on three split
plan-QA verdicts. Resolving those three verdicts is the critical path to the entire enrichment leg.

### THE ORDER OF WORK — ruled DL-207, two lanes IN PARALLEL

**LANE 1 — Tier-0 code starts FIRST and needs no cascade artifact.** Code-plan items 0 and 1
(DL-199 eviction, DL-198 deletion detection) are live silent corruption with a green CLI. Plan:
`docs/cascades/01-2026-08-09-t0-eviction/` (node RECORDS; the old `.md` is only a pointer). Item 0's
predicate half shipped; item 1 (deletion detection) has not. **`T0-SEAL` exists; the problem count is
in CASCADE STATE.**
**Scope per DL-208, which SUPERSEDES DL-199's scope correction. TWO SETS — do not conflate them, a
builder cannot derive the target set otherwise:**
- **INVENTORY = EIGHT locator-less kinds** across BOTH pipelines: `code.File`, `registry.SlotAnchor`,
  `code.ImportTarget`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`, `deps.Package.<ecosystem>`
  (DL-214).
- **IN-MECHANISM TARGET SET = SIX** — the inventory minus `code.ImportTarget` and
  `deps.Package.<ecosystem>`, which are VERIFIED unreachable by any path-keyed eviction mechanism and
  are OUT OF SCOPE for this unit. They are owed their own orphan unit (task #45).

**Never write "100% of doc nodes" (too broad) or "PDF-only" (too narrow); `doc.Section` mints a
locator and evicts correctly.**
Any fix may only OR-EXTEND the predicate — `contract.rs:5179-5216` asserts a locator-less node
SURVIVES eviction.

**LANE 2 — the plan re-cuts, concurrent with lane 1. THE TWO HALVES ARE NOW IN DIFFERENT STATES; do
not treat them as one item.**

**`d2-5.md` — RE-CUT DONE.** It lives at `docs/cascades/18-2026-08-29-d25/` as **103 `D25-`-prefixed
node records**, verified on disk 2026-09-02. The blocker graph is ACYCLIC and carries **ZERO dead
blockers**, so the four legacy RISKY-evidence cycles (`R1`↔`PR-R`, `R3d`↔`PR-R` among them) exist ONLY
in the superseded markdown. **`grep -c 'D25-' docs/cascades/d2-5.md` = 0 proves nothing** — it searches
the LEGACY file for the NEW prefix and returns 0 whether or not the re-cut exists; the re-cut was
written as records in a directory, never back into that file. `d2-5.md` remains correctly marked
"OPEN — NOT DISPATCHABLE" because it is superseded, not because the work is unplanned.
**What actually blocks D25 now is plan-QA, not the re-cut:** `D25-plan-qa-falsification-r7` is REFUTED
with 8 BLOCKING, and `check_nodes.py` on that directory is RED.

**`emb2.md` — RE-CUT STILL OWED, and it is a DIFFERENT UNIT from `emb-batch`.**
`docs/cascades/03-2026-08-10-emb-batch/` is cascade `EB` — the aggregate-batch budget defect
(DL-227/DL-231) — NOT the EMB2 re-cut. **EMB2 has no node records anywhere**; `emb2.md:5` still says it
must be re-cut, its six defects are unrepaired since 2026-08-09, and the `S1`–`S7` cross-namespace
collision is real. **Conflating the two has already produced one bad dispatch brief.**
⚠ `emb2.md:199`/`:201` mark EMB2-B and EMB2-D SUPERSEDED by DL-239 (replanned into
`docs/cascades/10-2026-08-26-mcp-vector/`), so the remainder is **C(part) · F2 · F3(part) · F4(part) ·
H · Z**, plus `SF1b` — not the "B, D, F2, F3, F4, H, Z" listed further down this file.

**RULINGS MADE 2026-08-09 — do NOT re-ask for these:**
- **FORK-3 is CLOSED by DL-206.** Spawn credentials resolve the declared key NAME against the
  orchestrator's LIVE PROCESS ENVIRONMENT at spawn time; a literal value is refused at the type
  level; `direnv`/`.env` is the documented population route; `key_command`/`apiKeyHelper` is
  DEFERRED as an RCE surface. **⚠ BLOCKER ON DL-206 PART 1, found after the ruling:** it names
  `crates/hylla-harness/src/seed.rs` as the home, but `xtask/src/env_guard.rs` bans `env::var`
  outside `hylla-config` and `hylla-harness` has NO `hylla-config` dep
  (`crates/hylla-harness/Cargo.toml:3` — "Reads NO std::env"). Also
  `hylla_config::resolve_secret_from_env` EXISTS (`providers.rs:417`), so no new env reader is
  needed, and `EnvVarName::parse` (`providers.rs:165`) is the public validated constructor DL-229
  called for. **The re-home IS DONE: `hylla-runtime::run::with_resolved_api_key` (`D25-CRED`) holds it,
  with a `hylla-config` path dep added under the DL-259 carve-out — a workspace-internal `path` edge is
  NOT the orchestrator-only case, which governs acquiring an EXTERNAL dependency. `hylla-harness` still
  reads no env, and the join lives above both crates.**
- **The PROTECTED range is RULED and applied** — `docs/PLATFORM_VISION.md:200-204` (widened from
  `:200-202`; the fusion ruling is at `:202-204`, `:200-201` is the omp ruling).
- **DL-209 hardened the Sol invocation** and ruled `ta`/`Tillsyn` INSPIRATION-ONLY, never authority.

### T0 — the part-built inventory

`T0-SEAL.json` exists. Problem count in CASCADE STATE.

`docs/cascades/01-2026-08-09-t0-eviction/` — 86 node records.
**SHIPPED:** `T0-D1-a`, `T0-D1-b`, `T0-D1-d`, `T0-D1-W`, `T0-D2-a`, `T0-D2-K` are `complete` — the
FK-1 five-arm UNION predicate and the FK-2 declaration layer, both described under WHAT LANDED.
**NOT SHIPPED:** `T0-D1-c`, all of `T0-D2-b1`/`b2`/`c`/`d1`/`d2`, `T0-A0`, `T0-B0`, `T0-C3`, `T0-C4`,
`T0-RETRO`, and both parents `T0-D1`/`T0-D2`.
**THE STRUCTURAL DEBT IS UNPAID:** its six plan-QA twins still carry `blocked_by` their own targets,
`T0-D1-a` and `T0-D1-b` are `complete` with both build-QA twins UNRUN, `T0-D1-d` has NO build-QA twins
at all, and `T0-D1-c`
declares crate `hylla-ingest` while owning a path only in `hylla-test-support`, which does not depend
on it.
Raw Sol JSONL retained at `docs/evidence/T0_PLAN_SOL_FALSIFICATION.jsonl`.

**Four revision rounds ran; all findings cleared. The recurring defect across all four was ONE class:
a fix applied at one site with its twin left standing elsewhere.** The remedy is mechanical — an `rg`
over all 86 records per changed token — and **that procedure is required for any future revision here.**

**ALL THREE PROBES ARE COMPLETE. Both hypotheses confirmed; the cascade is NOT vacuous.**
Evidence: `docs/evidence/T0_EVICTION_BASELINE.txt`, `T0_PARTIAL_INGEST_BASELINE.txt`,
`T0_P1_RANGE_PREDICATE.txt`, `FULL_{nodes,edges}_final.tsv`, four Sol JSONL rounds.

- **T0-P0** — legs A–D all CONTROL=RED. Leg B stranded **171 nodes + 87 edges, byte-exact to
  DL-199**. Leg A stronger than documented: rows WITH `file_path` set also survive a delete, so
  item 1 is independent of item 0. E1–E3 GREEN; E4 split (no-clobber holds, but "the guard fires" is
  unreachable via ingest — `reconcile.rs:214` deletes working rows before `apply`).
- **T0-P1** — the range predicate selects exactly the six in-mechanism kinds, nothing foreign, and is
  branch-scoped by construction. **But it plans as `SCAN nodes` as a single-statement `OR`.** A
  **UNION-of-arms** form returns the identical rows with four indexed SEARCHes. **ORCHESTRATOR
  RULED: UNION satisfies OR-EXTEND** — the constraint is semantic (never replace the `file_path`
  key), not syntactic. **Both prefix arms are required**; primary-only selects 5 of 6.
- **T0-P2** — **FK-1(d) whole-artifact restatement is INADMISSIBLE.** 17 nodes + 6 edges + 7
  embedding rows of a non-walked subdir survive. Removes the confound in P0's E3 control.

**SIX, NOT EIGHT.** EIGHT is the locator-less inventory; **SIX is the in-mechanism target set**
(`code.File`, `registry.SlotAnchor`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`).
`deps.Package.<eco>` and `code.ImportTarget` are VERIFIED unreachable by any path-keyed mechanism and
are out of scope — owed their own orphan unit, unconditionally.

**Remaining in T0: `T0-R1` and `T0-R2` are COMPLETE — the ruling is unblocked and owed NOW.**
Both returned RECOMMEND-not-decide verdicts, stream-audited, with the orchestrator byte-verifying
their decisive claims:
- **FK-1 → arm (c)**, the `NodeId`-range predicate ADDITIVE to the `file_path` equality, in
  **UNION-of-arms form with FOUR arms exactly** (primary-only selects 5 of 6; a loose range
  cross-hits `src/a.rs`). ~40 prod LOC over 2 files, reusing `idx_nodes_identity`. Arm (d) killed on
  T0-P2 evidence; arm (b) is structurally impossible (eviction reads the DB, not the batch, so a
  per-batch map cannot describe rows written by a prior ingest); arm (a) is 155 exhaustive literal
  sites + migration + new index + 8 producer mints and is ENTIRELY UNPROBED. **Conditions on (c):**
  four arms exactly · bounds helper single-sourced in `hylla-model` beside
  `corpus_concept_namespace` · TWO test locks (port-level in `contract.rs` forcing
  `self_test.rs:668-681` to mirror, plus unit-level bracketing every `NodeIdBuilder` composition) ·
  the working-row delta ruled explicitly before build.
- **FK-2 → arm (i) in DECLARATION-DRIVEN form** — `ingest.file_root_kinds` via
  `INGEST_DEFAULTS_TOML` through the hylla-config cascade, mirroring `PDF_GATE_DEFAULTS_TOML`, as a
  UNION of two reads: kind-read over file roots (covers the paper corpus) + `DISTINCT file_path`
  over open rows (covers build surfaces, whose name is NOT the path). **The declaration-driven form
  is what satisfies T0-FORK's §1 acceptance clause** — a bare compiled kind allowlist is the
  DL-196/197 violation Sol flagged BLOCKING on that node. Arm (iii) rejected (id→path is ambiguous
  at both boundaries and the only disambiguator is a filesystem probe of a file that no longer
  exists); arm (ii) held as fallback ONLY — its torn-inventory failure mode (inventory committed,
  apply rolled back) DELETES live windows, a worse class than the defect being fixed.
  **FK-2 is NOT moot**, because that would require FK-1 ruled (a) or persisted-(b), and neither is
  recommended.

**KNOWN UNMEASURED, carry into the ruling:** UNION wall-clock was never measured (plans only), and
there is no index on `kind` (`schema.rs:91-96`), so arm (i)'s HEAD read is O(open rows), unmeasured.

**Then:** re-plan `D1`/`D2` FROM the ruling (both carry mandatory re-plan triggers; they were
pre-scoped to one arm — `D1`'s 3-file scope fits FK-1(c) ONLY) → build.

**Treat every `file:line` below as a hint to re-derive.** Four rounds have now shown that
re-verification finds real defects every time, including in text written to prevent them.

### THE ORDERED CODE PLAN — recorded so it is not re-derived, REORDERED by DL-199

Data corruption outranks absent capability; both outrank ergonomics.

| # | unit | why here |
|---|---|---|
| **0** | **Eviction identity (DL-199, scope SUPERSEDED by DL-208)** | **THE PREDICATE HALF SHIPPED** — `apply.rs:1617-1623` five-arm UNION over `evict_id_bounds`; see WHAT LANDED. The unit is NOT closed: `T0-D1-c` and all of `T0-D2` past `T0-D2-a`/`T0-D2-K` remain. Inventory unchanged: eviction must reach **every locator-less kind, in BOTH the code and doc pipelines** — `code.File`, `registry.SlotAnchor`, `code.ImportTarget`, `doc.File`, `doc.Doc`, `doc.Page`, `doc.Chunk`, `deps.Package.<ecosystem>` (EIGHT per DL-208 as AMENDED by DL-214), of which SIX are the in-mechanism target set. **Not doc-only and not PDF-only; `doc.Section` DOES evict.** Fix the eviction KEY, not the locator — `locator: None` is correct per SPEC §6.6 — and only ever OR-EXTEND the predicate: `contract.rs:5179-5216` asserts a locator-less node SURVIVES eviction. |
| **1** | **Code deletion detection (DL-198)** | `pipeline.rs:1046` push inside the `Built` arm. Same family as #0 and still open after #0's predicate half; silent corruption with a green CLI. |
| **2** | **D2.5, RE-SCOPED (DL-204): route resolution + admission + engine composition** | **Plan of record = `docs/cascades/18-2026-08-29-d25/` (**133** `D25-` records; re-derive, this number moves). NEVER `docs/cascades/d2-5.md`, which is the superseded legacy table.** `crates/hylla-runtime/src/lib.rs` `pub mod admission;`, `pub mod routes;` and `run` are ALL real — `admission.rs` is 744 lines with a PRODUCTION caller at `hylla-cli/src/cmd/capability.rs`, and `run` ships `with_resolved_api_key`. `hylla-cli/Cargo.toml` links `hylla-runtime` AND `hylla-audit`; `hylla-workflow`/`hylla-harness` are reachable transitively, so the gap was never crate linkage. **`hylla workflow run` is still a DEFINITION LOOKUP that never executes** — and that is BY DESIGN, its module doc deferring engine assembly to `hylla-runtime`. **FORK-3 is CLOSED by DL-206 — do not re-ask it.** **THE LIVE BLOCKER IS THE ASSEMBLY LAYER ITSELF (DL-283):** `AgentRoute` is constructed nowhere in production, `routes::to_harness_profile` and `admit` have zero production callers, and `Engine::new` has none either — **its ONLY non-`cfg(test)` caller is the example binary `crates/hylla-workflow/examples/kanban_demo.rs:214`, which `--all-targets` compiles but no product path runs, so do not cite it as a call path** — so the resolver, the admission gate and the spawner all exist with nothing joining them. DL-206 IS owned and its mechanism built by `D25-CRED`; what remains is four seams (route-table assembly, resolution at that point, runtime composition, CLI execution), with `D25-N2d` FIRST because it changes the assembly signature. `harness.rs`'s empty `env` is CORRECT and probe-proven as DL-164 working — do not undo it. `D25-SEAL` is blocked behind a terminally-failed r7 and can never pass; **cascade 18 has TAKEN the DL-237 exit, so builders dispatched under that exit did not bypass the seal.** |
| **3** | Vector read leg (DL-194) — **a LARGE unit** | The MCP read path SHIPS (`tools/search.rs:498`); what is missing is scoping and time-travel. **Do NOT scope the `COUNT`**: DL-201 refuted that by execution — `vector_top_k` ranks globally and filters afterwards, so a scoped `fetch_k` returned 0 hits where the true scoped top-2 is 2. That is a silent undercount, worse than the O(N) scan. Real mechanism = per-scope PARTIAL ANN indexes (executed, works), plus a `kind` column or JOIN, plus a temporal parameter `top_k` does not have. Size it fresh. |
| **4** | DL-195 raw→semantic kind normalization | Prompt axis matches 3 of 92 kinds. Must ship as a user-editable DEFINITION, fail-loud on undeclared kinds — never a compiled map. |
| **5** | DL-193 generation path through the harness | The OAuth leg is orphaned. `hylla-runtime` HAS a reverse dep — `hylla-cli` — so the gap was never crate linkage; it is the absent assembly layer (DL-283). Follows #2. |
| **6** | DL-189 fallible Tauri startup | |
| **7** | Compiled-policy → definitions | `DEFAULT_DENY_TOOLS`, `HookLimits`, `ChunkParams`, **`resolve_pdf_gate_caps` (zero prod callers — declared caps silently ignored)**, `Judge`/`Fusion`/`HookKind`/`FailureMode`. All are §1 hardcodes-nothing violations. |
| **8** | EMB2 re-cut against `SF1`; `SF1b`; the 13 duplicates | `SF1b` is owed and was summarized nowhere until now. |

**A doc that has been "corrected" is not therefore correct.** The orchestrator defect shapes and
their controls are `docs/CASCADE_METHODOLOGY.md` §3.1 and §11.3.

### THE FIVE THAT REORDER EVERYTHING — evidence inline, all orchestrator-verified

| # | finding | evidence | ruling |
|---|---|---|---|
| **1** | **DELETION DETECTION IS BROKEN.** A vanished file's nodes+edges stay `version_end IS NULL` at HEAD **forever**; the CLI reports success. | `pipeline.rs:1040-1051` — `evict_file_paths.push(path)` sits INSIDE the `FileWork::Built` arm (`:1046`), so an unwalked file is never listed; `apply.rs:1628` iterates only that list; **no reconciliation pass exists**. Executed: `rm b.rs` + re-ingest → all 4 nodes still open. The SECOND defect of this pair — the eviction predicate missing `file_path IS NULL` kinds — is FIXED by the five-arm UNION (`apply.rs:1617-1623`); this one is not, and the fix does not help a file that is never listed. | **DL-198** |
| **2** | **RESOLVED — vector search ships through MCP.** | `hylla_search::vector_search` (`crates/hylla-search/src/vector.rs:27`) has a PRODUCTION caller at `crates/hylla-mcp/src/tools/search.rs:498`. Acceptance probe passed 2026-08-27 against a real model; evidence `docs/evidence/MV_P1_MCP_VECTOR_E2E.txt`. What remains is the TEMPORAL leg: `top_k` is HEAD-only. | **DL-194** |
| **3** | **NO SUMMARY GENERATOR; the OAuth leg is ORPHANED.** | `cargo tree -p hylla-enrich` → no `hylla-llm`, no `hylla-harness`. MCP sampling absent repo-wide. `hylla-runtime` HAS one reverse dep, `hylla-cli`; `admission` and `run` are BOTH real modules, `admission` with a production caller. What is missing is the assembly that would join them (DL-283). | **DL-193** |
| **4** | **THE PROMPT AXIS MATCHES 3 OF 92 KINDS, coincidentally.** | bage emits RAW tree-sitter kinds (`inspect.rs:141-188`); `builder/code.rs:700` stores them verbatim. Measured: `DISTINCT recognized=3 unknown=89`, `INSTANCES 573 / 1054144`. 9 of 10 `CodeBlockKind` variants unreachable. `from_bage_kind` has **zero production callers**. | **DL-195** |
| **5** | **RESOLVED — the canonical embedding resolver is the ONLY one, and every host is wired to it.** | `content_runtime.rs:305` is the sole definition; callers enumerated in MEASURED CODE DEFECTS above. The claimed residue — a CLI-wide reject — is an OPEN FORK, not owed work: `resolve_embed_content_dim` (`common.rs:222`) tolerates absence deliberately, and building the universal form would cost a CLI-reachable behaviour without reddening any test. See the ruling request above. | DL-191 lane D |

### ALSO BLOCKING, same sweep
- **The constitution's security posture was FALSE.** §1 said "tight ALLOWLIST (never a denylist)"; both adapters ship `DEFAULT_DENY_TOOLS` (`claude.rs:38,88` unconditional; `omp.rs:60`). **Dev ruled the DENYLIST IS CORRECT AND WANTED for context minimality (DL-197)** — but it must ship as a user-editable DEFINITION, not a compiled constant, and the measured-bypass finding about AUTHORITY still stands.
- **§10 contradicted §1** on compiled kinds: the row claimed judge/fusion/MAST are "shipped DEFINITIONS"; `def.rs:114/122` `Judge{`/`Fusion{` are compiled variants and **zero definition assets exist** (DL-196).
- **The "hard" 70% coverage floor silently degrades** — `xtask/src/main.rs:138-145` warns and returns `Ok(())` when `cargo-llvm-cov` is absent (DL-196).
- **`app/src-tauri` is compiled by NO automated gate** — `xtask` is `--workspace`, `app/` is excluded, and the only CI reference is `release.yml`.
- **Identity is SLOT-INDEXED**: delete `alpha`, add `gamma` → `node_id=…/alpha`, `name=gamma`, plus a `renamed-to` edge whose target node **does not exist** (DL-198).
- **Enrichment context is HALF-DELIVERED**: R5 makes the frontier WAIT on `imports` deps (`handlers/ready.rs:125`), then `EnrichmentContext` (`handlers/context.rs:332-344`) hands the agent **containment children only**. Pure cost, no benefit (DL-198).
- **13 duplicate abstractions**, incl. `"concept.Concept"` hand-typed at 7 sites — one of which is a lagom `check_write` **security gate** with zero compile signal.

### WHAT IS SOUND — verified, do NOT re-litigate
**⚠ A "do NOT re-litigate" list carries the SAME evidence bar as a blocking claim, because it
removes things from scrutiny. This one has already carried a false entry (DL-200 ruling 2).**

Three temporal tiers real + distinct, `snapshot_versions` mapping, injective git-hash index ·
**supersede-by-window-close WORKS** (`apply.rs:3186-3199`, executed 3-window proof) ·
**enrichment parallelism works and the docs describe it correctly** — `ready.rs:83-97` gates
per-unit on `deps_satisfied`, `level` is carried and never read, so depth-15 and depth-5 dispatch
together with no barrier; `SPEC.md` `INV-090`/`INV-091` state this ·
ineligible-node deadlock guard works · `PLATFORM_VISION.md:200-204` PROTECTED · ConceptGroup rename
holds at all four wire sites · `cg-rename.md`'s full inventory arithmetic and all 8 must-not
baselines re-derived independently and HOLD · `d2-5.md`'s `AgentRoute` 11-field enumeration is
line-exact · `LlmError::Timeout` EXISTS (`hylla-llm/src/traits.rs:36`) and `BoundedEmbedder` IS
shipped (`embedding.rs:559-560`).

**NOT sound, and each was once on the list above:**
- **The fixture server IS one copy.** `spawn_repeating_fixture_server` is defined once, at
  `hylla-test-support/src/fixture_server.rs:122`; `hylla-llm/src/guard.rs:351` imports it and `:474`
  calls it. Whether the `HTTP/1.1 400 OK` status-line defect survives inside that single copy is
  UNVERIFIED — re-derive it before restating `SF1b` (DL-190).
- **SPEC's DL-186 amendment is NARROWER than its ruling.** It tracks DL-186's clauses but OMITS the
  ruling's explicit "NOT YET IMPLEMENTED" clause (`MVP_DECISIONS_LOG.md:5463-5464`), while
  `--capability` is REQUIRED and non-empty (`cmd/workflow.rs:52-53`, a bare `String` with `NonEmptyStringValueParser`, test-locked at `:150-163`) and is read NOWHERE. Per `HYLLA.md`'s header
  a summary narrower than its record is the defect. SPEC `T1-strict` carries the clause and names the
  lagom seal, excluding `DEFAULT_DENY_TOOLS` — a denylist, not a boundary.

**A "fixed" marker retires an item, so it is worse than an open TODO when false. Never write "fixed"
from intent; grep for the edit.**

### STILL OWED — the plan artifacts, NOT yet fixed
`docs/cascades/*` received amendment blocks (4 of the then-5 `.md` files — `self-loop-guard.md` did not) but were NOT repaired this round. **`docs/cascades/` holds 32 node-record DIRECTORIES (`00-2026-08-09-pdfcaps` … `31-2026-09-02-e2e-corpus-race`) plus 7 `.md` files; `t0-eviction.md` is a pointer stub, not a node table. Re-derive with `ls docs/cascades/` before acting — this count moves every session.** **⚠ The amendment blocks were inserted at the TOP of each file, which SHIFTED every line number cited inside them; re-derive any `:N` in a cascade amendment before acting on it.** **BLOCKING for the next planning
session:** `d2-5.md` has **4** RISKY-evidence cycles (two are length-2 self-deadlocks: `R1`↔`PR-R`,
`R3d`↔`PR-R`) · `d2-5.md` closed the `credentials` defect in the **WRONG DIRECTION** (it cites
DL-171; **DL-188 is later** and rules the key NAME is persisted) · **api-key routes are structurally
unspawnable post-D2-α** (`harness.rs:398 env: BTreeMap::new()` → `adapters/mod.rs` `MissingApiKeyValue` (`hylla-harness/src/adapters/mod.rs:177`))
and `d2-5.md` names no D2-γ edge · `emb2.md` has **19 dangling `blocked_by` ids**, including a
retired `A-fn` still referenced by 5 edges · `emb2.md:41-46` names an already-closed blocker
(`LlmError::Timeout` exists) and `:29-38` re-plans already-shipped `BoundedEmbedder` work ·
`d2-5.md:302` CO-DOC orders a `HYLLA.md` row that already exists · **17 cross-file id collisions**,
worst being `S1`–`S7` used simultaneously as emb2 shared-abstraction ids AND d2-alpha Sol-finding
ids · all six legacy `.md` files carry a `## Status` line; `self-loop-guard.md` is the one that did NOT receive a round-2 amendment block · `d2-alpha.md` opens on a FALSE present-tense
security claim (the leak is fixed). Full evidence: this session's lane reports.

## 0-DEMOS. THE THREE MVP DEMOS — BLOCKER STATE, rows re-verified 2026-08-09

**Do not plan demo work without reading this. ALL THREE are blocked.** Re-derive every cited
`file:line` before acting — they drift.

| demo | state | verified blocker |
|---|---|---|
| **A — CODE vuln** | **BLOCKED — and harder than B** (DL-174) | SIX absent preconditions, byte-verified: no Python dep ecosystem (`hylla-ingest/src/surfaces/lockfile.rs:36-40` = Cargo/Npm/Pnpm only, no Python `ManifestParser`) · no out-of-corpus fetch (`hylla-cli/src/cmd/ingest.rs:141`+ — `IngestArgs` takes a local path; RM9 deferred) · dep graph is WITHIN-CORPUS with ZERO recursion (`hylla-deps/src/nav.rs:1-12`) · SARIF ingest has ZERO production callers (`hylla-checks/src/sarif_ingest.rs:82`) and no advisory source, so the real JOIN (`hylla-deps/src/join.rs:246`) currently joins dep-DRIFT, not CVEs · zero code prompts reach production and Python's raw bage kinds fail `from_bage_kind` (`prompts/mod.rs:96`) · **needs D2.5 exactly as B does.** RUNTIME confirmation is RULED to happen OUTSIDE Hylla (DL-174) — RM19 stays deferred. |
| **B — PAPERS/fusion** | **BLOCKED — but CLOSEST, and its remainder is fully ruled** | `rg 'fusion::fuse' crates/*/src` → **ZERO call sites**; the engine never calls fusion. SHIPPED: `hylla workflow run`, the `hylla-runtime` crate, `routes::to_harness_profile`, `audit.db` v3 + `AdmissionRecord`, `SpawnLineage`. **⚠ `hylla workflow run` is a DEFINITION LOOKUP, NOT EXECUTION** — the handler ends at `db.workflow_get(&id)`, BY DESIGN, its module doc deferring engine assembly to `hylla-runtime`. `admission` and `run` are BOTH real modules now; what does not exist is the assembly that would call them (DL-283). **REMAINING = FOUR named units, FULLY RULED (DL-186/187/188), SIZED in `docs/cascades/d2-5.md` (32 nodes across 4 lanes):** `S5a` verify-capability · `S5b` fail-closed `admit()` · `S5c` route resolution across the 11 `AgentRoute` fields · `S8` engine composition. **PLAN DEFECTS OWED BEFORE DISPATCH:** (1) `credentials` has no declared source — `d2-5.md` closed it in the WRONG DIRECTION citing DL-171 when **DL-188 is the later ruling** and persists the key NAME (the amendment at `d2-5.md:23` already records this; the body claim is what must change); `SpawnCredentials::Subscription{auth_source}` needs an absolute path present in NEITHER `agent_routes` NOR `HarnessProfile`; and the api-key RESOLVER now exists (`hylla-runtime` `run::with_resolved_api_key`, `D25-CRED`) but has **no production caller**, because no assembly layer exists to host one (DL-283). `harness.rs`'s empty `env` at FOUR sites — the fourth being the omp default, the ONLY shipped `ApiKey` profile, declaring `OPENROUTER_API_KEY` — is DL-164 working as designed and must not be undone. (2) The RISKY-evidence graph is cyclic in **FOUR** places, two length-2 self-deadlocks (`R1`↔`PR-R`, `R3d`↔`PR-R`). **⚠ DL-193 WIDENS THIS ROW: there is NO SUMMARY GENERATOR, MCP sampling is absent repo-wide, and the OAuth leg is orphaned — so D2.5 gates summaries and concepts too, not just fusion.** Admission ruled **T1-strict** (DL-186). |
| **C — GRAPHIFY PARITY AND BETTER** | **BLOCKED — but only on BUILD now** | Rename SHIPPED (`ConceptGroup`, DL-173). **ALL FOUR rulings CLOSED** (R1 = imports-weighted, DL-149; R2 = Infomap/map-equation; R3 = significance not load-bearing for MVP; R4 = γ declared fail-loud). Remaining blocker is real build effort: **ZERO topological detection exists** — no Louvain/Leiden/modularity/Infomap/SBM anywhere; the only graph algorithm in-tree is Tarjan SCC condensation in `hylla-enrich`. **KNOWN COST: Infomap's Rust availability is bad (404 repo / alpha-only) ⇒ likely FFI or from-scratch.** |

**THE CRITICAL PATH IS SHARED: D2.5 + PR1a sit under EVERY demo, C included.** §3 states the demos run
through REAL Hylla workflows (⇒ D2.5); §4 states PR1a is BLOCKING and **re-ingest IS required.**
**Finish the shared path before choosing a demo — the choice matters less than it appears.** D2.5
additionally gates A and B specifically.

**⚠ EMB2 WAS REMOVED FROM THAT LIST 2026-09-02 — the claim was CIRCULAR and is now REFUTED by
execution.** This block used to justify it with *"§2 states EMB2 BLOCKS THE DEMOS"*, and §2's only
authority for it was its own heading. **The three per-demo rows above name lockfile/SARIF/prompts/D2.5
(A), fusion/D2.5 (B) and Infomap (C) — NOT ONE of them names EMB2.** A falsification lens then attacked
the one path that could have made it true — an ingest publishing with eligible content and no
embedding, which would violate §1's EMBEDDINGS-REQUIRED graph-validity invariant — and REFUTED it:
`crates/hylla-ingest/src/pipeline.rs:1125-1130` returns `IngestError::MissingEmbeddingDeclaration`
before ANY write, and all four production hosts either supply the runtime or fail loud (CLI
`cmd/ingest.rs:274-281`; MCP non-`Option` by construction `hylla-mcp/src/lib.rs:333,476`; devserver
`bin/devserver.rs:504-510`, which cannot even start undeclared; Tauri `app/src-tauri/src/hylla.rs:323-334`
→ `FeError::UnresolvableContentEmbedding`). `-p hylla-ingest --test embedding_pipeline` = 5/5 at HEAD.
EMB2's verified remainder is **const de-duplication and fail-loud posture** — three definitions of
`EMBED_CONTENT_ALGO` all holding the IDENTICAL value, so there is no behavioural drift to find.
**CAVEAT, per DL-140: that lens was the OPUS FALLBACK, not Sol, so no independent cross-family lens
was obtained on this unit.** The circularity above is checkable without one; the execution result is
not independently confirmed.

**IF YOU WANT A DEMO BLOCKER ON THE EMBEDDING LEG, LOOK AT `emb-batch`, NOT EMB2.** The aggregate-batch
defect (`docs/cascades/03-2026-08-10-emb-batch/`, cascade `EB`, DL-227/DL-231) is the one that could
break a demo re-ingest at whole-worktree scale. `hylla-llm/src/batch.rs` exists and `guard.rs`'s
`plan_batches` is wired, but the fix has NOT been verified against a real ~8.3M-token corpus. That is
unproven, not proven-broken.

## 0. WHAT HYLLA IS FOR — read this before scoping anything

**Hylla finds GROUNDING MOMENTS: verifiable connections between previously disparate bodies of
information.** A cancer paper ↔ coral reef growth ↔ a result in topology. Everything else is how we
get people to look. Full thesis, including the concept-prompt requirement that makes it possible at
all: **`/Users/evanschultz/Developer/hylla/hylla/GROUNDING_MOMENTS.md`** (bare dir, deliberately not
in git). **Every agent running an e2e demo MUST be given that file's content in its dispatch.**

- **Concepts are DELIBERATELY vague** — LLM-driven, esoteric, cross-domain-capable. That looseness is
  what makes a panda-behaviour ↔ coral-growth parallel expressible. Vague in MEANING, exact in
  IDENTITY. A concept extractor emitting crisp domain-local nouns produces a taxonomy, and taxonomies
  never surprise anyone.
- **Communities are the genuine graph-theoretic layer**, and they GROW AND CHANGE AS CONCEPTS DO.
  Neither half alone yields a grounding moment.
- **Sold on** GDD (an IDE for LLMs), the harness-of-harnesses context reduction, workflow
  flexibility, graphify parity. **Actually is** the grounding-moment engine.

**Apply `HYLLA.md` §1's first rule — it is stated there and nowhere else.** What belongs HERE is the
consequence: **the CODE does not conform yet, and that gap IS the work.** If a unit you are about to
build would compile in a workflow, fusion, taxonomy, hook, tool, or isolation policy: STOP, it is
wrong. Current violations are inventoried in §4b.

## 1. LIVE STATE

- **CI: re-derive it, never quote it from here.** `git rev-parse --short HEAD` AND
  `gh run list --limit 5 --json conclusion,headSha,name`. As of 2026-08-09 both `88e3a07f` and
  `7bd7e374` concluded **ci = success**. **`ci` and `coverage` are DIFFERENT WORKFLOWS and conflating
  them has already caused a false claim here:** `coverage` is **nightly SCHEDULED**, not
  push-triggered — check it separately with `gh run list --workflow coverage`, and do not read a green
  `ci` as covering it. **Never read any bullet here as "HEAD is green", and never treat a shell exit
  code as the verdict** (ARTICLES.md B5 #1).
- **SIBLING REPO `lagom` HAS UNCOMMITTED WORK — `/Users/evanschultz/Developer/hylla/lagom/main` @
  `5c7ac1a`.** Two modified files (`crates/lagom-core/src/policy.rs`,
  `crates/lagom-proxy/src/lib.rs`), `just ci` GREEN (90 core / 33 config / 28 proxy / 21 cli / 18
  roundtrip, 0 failed; plus `tests/e2e_real_upstream.rs` reporting 1 IGNORED — a named skip, not a pass). **LAGOM'S GOVERNANCE APPLIES THERE, NOT HYLLA'S:** its own `CLAUDE.md`,
  `CASCADE_METHODOLOGY.md`, `SPEC.md`; gate is `just ci`; droplet budget ≥3 symbols / >80 LOC / >3
  files; **NOBODY BUT THE DEVELOPER RUNS GIT THERE.** See §7.
- **Unpushed:** re-derive with `git rev-list --count origin/main..HEAD`. Never quote a number here.
- **Graphify metrics are VOLATILE — re-derive from `graphify-out/graph.json` immediately before use;
  never quote a figure from this file.** A snapshot taken 2026-08-08: 16,218 nodes, 42,880 links, 716
  communities, 360 of them spanning multiple files. **The edge key is `links`, NOT `edges` — reading
  `edges` yields nothing, which is NOT the same as no edges.** Rebuilds on commit; refresh BEFORE
  dispatching any drop (`docs/CASCADE_METHODOLOGY.md` §11.1).
- **Memory layer:** re-derive the entry count from
  `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/MEMORY.md`; never quote it here.
- 13 `cas_*` agents; `/cascade` skill at `main/.claude/skills/cascade/SKILL.md`.

## 2. THE BUILD ORDER

### D2 — the MVP blocker, SPLIT into four drops (DL-160)

`hylla-harness/src/workflow.rs:224` `WorkflowAgentSpawner` (`impl AgentSpawner` at `:257`) is a
**COMPLETE production spawner** — RunDir isolation, lagom mint + re-verify, promote-to-`audit.db`,
cancel bridging — with **zero PRODUCTION callers**; its only drivers are
`hylla-harness/tests/workflow_spawn_live.rs:267` and `workflow_spawner_live_binary.rs:217`. The
ENGINE likewise has zero PRODUCTION callers. **`Engine` + that spawner composed END TO
END with ZERO production LOC changed** (DL-171, probe D2.5-P1), verified by a real promoted
`audit.db` row. **The gap is route resolution + admission, NOT engine or transport work — anyone
planning D2.5 as an engine change is planning the wrong unit.** Constraint found by the same probe:
the wiring SHOULD be a NEW CRATE — `hylla-harness` has no
`hylla-settings` dep, `hylla-workflow` does not re-export `SettingsDb`, and NOTHING in the workspace
depends on `hylla-harness`. **This is a LAYERING RULING, not a compile constraint** —
`hylla-harness/Cargo.toml:3-4` states the no-dep rule as policy ("typed serde boundary instead"), and
`hylla-settings` does not depend on `hylla-harness`, so adding the edge WOULD compile.
`docs/DEFERRED.md:181` names that alternative.

- **D2-α — schema v10 + SECRET ELIMINATION. ✅ DONE, CI-green, both QA lenses satisfied.**
  **Residuals, do NOT read this as blanket secret elimination:** freelist pages from pre-v10
  `UPDATE`s are untouched (no `VACUUM`); the `migration.v10.env_dropped` marker row is user-writable
  and a pre-existing STRING is indistinguishable from a harvested name; parse boundaries outside
  `hylla-settings` are UNAUDITED (DL-169). Named follow-up: have `setting_set` REJECT writes to
  reserved `migration.*` keys. Full scope and method: §4b "Secrets".
- **D2-β — `argv` + `name` PK. ✅ DONE, schema v11, all four transports green**, including the
  harness browser e2e (`app/tests/e2e/settings-harness.spec.ts:208-210`, three breakpoints). Every
  leg locks `argv` against shell-splitting with an embedded-space element
  (`["claude","-p","two words"]` stays 3). DL-179's data-loss bug is a PERMANENT crash-replay test
  that goes RED with `F3: harness_profiles PERMANENTLY LOST`. DL-178's divergent-`headless_cmd`
  refusal is executable.
  **⚠ THE TYPE COLLAPSE DID NOT HAPPEN.** `hylla-harness/src/profile.rs:120-157` **STILL declares the
  4-way split** — `prefix: Vec<String>`, `cmd`, `headless_cmd`, `args`. Only `hylla-settings` was
  converted, so **`HYLLA.md` §1's `split prefix/cmd/headless_cmd/args (profile.rs)` pending-defect
  bullet REMAINS OPEN and is CORRECT.** **DL-183 ruled LAYER-ABOVE:** the conversion lives in
  `hylla_runtime::routes::to_harness_profile`, NOT a new leaf crate. Argv-izing `hylla-harness`
  (≫100 prod LOC across 8 files + 3 insta snapshots) remains independently valuable and unclaimed.
- **D2-γ — placeholder substitution AND ENFORCEMENT** (`${RUN_DIR}` form, `$${` escape), plus the
  adapter argv rewrite. Hylla must verify every REQUIRED placeholder was declared and hard-fail —
  substitution alone is the half §1 forbids.
- **D2-δ — wire surfaces:** devserver, Tauri, FE/TS.

**ONE production entry point for `hylla-workflow`:** a shared wiring crate, with `hylla workflow run`
as the FIRST caller; MCP second. G12 does NOT require MCP triggering. Spawn containment is spec'd at
`SPEC.md` §14.2.1 — enforced at workflow ADMISSION, not only at `AgentSpawner`, because a fresh CLI
process otherwise resets lineage to depth 0.

**D2.5 — LANDED (crate `hylla-runtime`):** `audit.db` schema **v3** + `workflow_admissions` ·
`AdmissionRecord` + `record_admission` (duplicate `workflow_run_id` → typed error, NEVER
overwrites — mutation-tested) · `SpawnLineage` + `EngineError::MissingSpawnLineage` · the
`hylla-runtime` crate · `routes::to_harness_profile` (argv round-trip locked through the REAL
`SpawnRequest::from_profile`) · `hylla workflow run` in the CLI command tree + `--json` report.
**LEFT: admission itself (`S5a` verify capability, `S5b` fail-closed `admit()`), route resolution
across all 11 `AgentRoute` fields, and engine composition (`S8`).**
**ADMISSION IS RULED T1-STRICT (dev, 2026-08-09):** `hylla workflow run` REQUIRES a capability;
there is **no top-level branch to fall into**. Probe D2.5-P2 measured that NO unforgeable child-side
signal exists — `env_clear()` is total, cwd/env/ppid are all child-settable, the RunDir is not
confinement (child read AND wrote outside it via `../../..`), and T1's unforgeability rests on the
TOOL ALLOWLIST, not on the `settings.db` row. **Document that dependency or it "looks like security".**
**`pin_tools` SOURCING IS RULED BY DL-286 (dev-ruled 2026-09-02) — DL-176's in-process clause is
SUPERSEDED.** The CALLER supplies the tool inventory, the resolver takes it as an ARGUMENT, and
`hylla-runtime` ENFORCES what it was given and sources nothing.
**The reason is SCHEMA FIDELITY plus §1's first rule.** `hylla_harness::gate::ToolDef` is reachable
from `hylla-runtime` today with no manifest change (`hylla-harness/src/lib.rs:21` `pub mod gate`,
`gate.rs:40` re-exports it, `hylla-runtime/Cargo.toml:20` depends on the crate), so hand-constructing
an inventory there COMPILES. `rg 'hylla-mcp|rmcp' crates/hylla-runtime/Cargo.toml` → **exit 1**
proves this much: the crate cannot reach the live rmcp router, so it cannot obtain FAITHFUL SCHEMAS —
and DL-176's own measurement is why that bites, since the static registry supplies no `input_schema`
(`docs/MVP_DECISIONS_LOG.md:5884-5885`) and `compile_authority_overlay`
(`crates/hylla-harness/src/gate.rs:600`) reads exactly that field at `:624` and `:652`. A hand-built
inventory would therefore be a COMPILED tool list a user cannot override by declaration, which §1's
first rule forbids.
**The second half of DL-286 is not optional:** the inventory itself becomes a USER DECLARATION,
because a tool pin is a POLICY and §1's first rule is that Hylla hardcodes none — part (a) says only
how the list arrives, and left there the next implementer hardcodes one in the caller.
**THE SHAPE IS RULED, AND IT WAS ALREADY RULED BEFORE DL-286 POSED IT AS A FORK.** `DL-188`
(`docs/MVP_DECISIONS_LOG.md:5387`, ruling `:5393-5394`) governs: a user-declared `agent_routes`
surface in `settings.db`, keyed by `agent_type`, type-checked on load, FAIL-LOUD on any missing
field — and `:5404` names `pin_tools` among the `AgentRoute` fields whose persistence was never
built. So this row and the `S5c` line in §"REMAINING = FOUR named units, FULLY RULED (DL-186/187/188)"
above agree: the pin is a COLUMN on a table DL-188 already ruled, never a fourth surface.
`D25-R3P` ruled it a declared wire-name SET, **names only** — `input_schema` is a live-router fact
that must be DERIVED, so a persisted copy would drift into `hylla-harness/src/gate.rs:669`
`SchemaDrift`. `D25-R3h` (a `harness_profiles` column) is REFUTED on bytes and `failed`:
`harness_profiles` is keyed by HARNESS (`hylla-settings/src/harness.rs:300-301`, `default_profiles`
`:509` minting claude/codex/omp) while a tool pin is per-ROLE, and two roles run on one harness.
**TWO GUARD SCOPES THAT ARE NOT OBVIOUS, both measured.** The hardcode will land in `hylla-cli` (the
`D25-R3g` caller) or in `hylla-mcp` (the `D25-R3f` producer), NOT in `hylla-runtime` — a guard scoped
to `crates/hylla-runtime/src` watches the wrong crate. And **a compiled SEED is how a hardcode enters
looking declared**: `seed_default_harness_profiles` (`hylla-settings/src/harness.rs:260`) has four
live production callers, so a parallel `seed_default_agent_routes` would ship every user a tool set
they never declared AND make any fail-loud NULL guard dead code, because production rows would never
be NULL. DL-176's stated cost still stands: whatever produces the inventory duplicates what WF5C will
generate, and that deletion is owed.

### GENERATION ARCHITECTURE — how Hylla is SUPPOSED to produce summaries and concepts, and what is actually missing (DL-193, 2026-08-09)

**READ THIS BEFORE SCOPING ANY INGESTION, ENRICHMENT, OR CONCEPT WORK.** Every fact below was
byte-verified or `cargo tree`-verified; treat each as a hint to re-derive.

**The ruling is DL-193 and is stated in `HYLLA.md` §1 — not restated here.** It adds no design; it
makes the code match the ratified one. **Conformance state — the current violation with its
anchors — is §4b "Generation path", which is the single home for it.** DL-193 is a TARGET: any doc
sentence saying generation *runs* through harness agents is FALSE today.

#### AUTH — **FOUR** disjoint systems, and only one can do OAuth

| crate | type | modes | OAuth? |
|---|---|---|---|
| `hylla-llm` | bare field `api_key: Option<String>` (`openai_compat.rs:32-36`) | token, or nothing | **NOT REPRESENTABLE** |
| `hylla-config` | `ProviderAuthMode` (`providers.rs:69-77`) | `None \| ApiKey` | no |
| `hylla-harness` | `AuthMode` (`profile.rs:49-65`) | `Subscription \| ApiKey \| None` | **the ONLY one** |
| **`hylla-settings`** | **`ApiAuthMode`** (`harness.rs`, `parse` ~`:76-84`) | **`subscription \| api_key` — NO `none` arm** | persistence side |

**THE DEFECT THE OMISSION HID: `AuthMode::None` IS UNREPRESENTABLE IN `settings.db`.**
`hylla-harness::AuthMode` has three variants; `hylla-settings::ApiAuthMode::parse` has arms for only
`subscription` and `api_key`, so `"none"` round-trips to `SettingsError::CorruptRow`. **A declared
authless harness — local Ollama, LM Studio, any no-auth endpoint — cannot be persisted.** That is a
HYLLA.md §1 enforce-the-declaration violation: the user declares something valid and Hylla cannot
store it. Re-derive the exact line numbers before acting; this is a named, unowned code fix.

**AND THE OAUTH LEG IS ORPHANED:** `cargo tree --workspace -i hylla-harness` → only `hylla-runtime`;
`cargo tree --workspace -i hylla-runtime` → **ZERO reverse deps**. `hylla-cli`/`hylla-mcp`/
`hylla-fe-api` do not depend on `hylla-harness` at all. `hylla-runtime`'s `admission`/`run` are empty
braces. **Nothing in Hylla can spawn an agent.** `default_claude()` — the subscription-authed profile
— has zero production callers.

**⚠ THE `--bare` TRADE, ruled 2026-08-07, is load-bearing and easy to re-break.** `claude --help`:
under `--bare`, *"Anthropic auth is strictly `ANTHROPIC_API_KEY` or `apiKeyHelper` via `--settings`
(OAuth and keychain are never read)"*. So `--bare` **disables OAuth**. It was REMOVED from
`default_claude` so subscription auth works at all — at the documented cost
(`defaults.rs:67-69`) of losing `~/.claude` / `CLAUDE.md` / `.mcp.json` / hooks / skills / plugin
auto-discovery suppression. **A subscription-authed agent spawned today INHERITS the user's
`~/.claude` context.** `defaults.rs:71` states it plainly: *"What remains today is config ROUTING,
NOT zero-inheritance."* A guard test (`no_subscription_default_combines_bare_with_subscription_auth`)
prevents a future default from silently reintroducing the contradiction. **Replacing that suppression
by non-auth-breaking means is a NAMED FOLLOW-UP that is not done.**

**⚠ DL-189 — A BLOCKING DESKTOP DEFECT.** `app/src-tauri/src/hylla.rs:372-373` — `init_state()` does
`block_on(build_state_with(None)).expect(...)`, registered at `lib.rs:198` via `.manage(...)`.
**Once EMB2-F3-r makes an absent `[models.embed_content]` a typed reject, EVERY desktop install
without that declaration panics at setup**, and in a bundled `.app` stderr is invisible — the user
gets a window that never appears and zero diagnostic. Dev-ruled **BLOCKING, explicitly NOT deferred
behind EMB2**, and it OWES A NAMED DROPLET (fallible Tauri setup + a user-facing error surface).
**A session dispatching F3-r without this ships a silent non-launch.**

#### WHAT DOES NOT EXIST AT ALL
- **NO SUMMARY GENERATOR.** `cargo tree -p hylla-enrich --edges normal --depth 1` shows **no
  `hylla-llm` and no `hylla-harness`**. The crate is gate + queue + CAS-write only. Hylla ACCEPTS
  summaries via `hylla_submit_summary`; the text must come from an agent the user drives themselves.
  `rg 'AgentSpawner|SpawnRequest|HarnessProfile'` in `hylla-enrich` → **zero**.
- **MCP SAMPLING IS ABSENT.** `rg 'sampling|create_message|CreateMessageRequest' --type rust` →
  **zero, repo-wide.** HYLLA.md's "MCP sampling = optional fast path" describes nothing that exists.
- **`packaging/lagom/enrichment.toml` declares the sealed 5-tool allowlist for an enrichment fleet
  and has NO SPAWNER TO CONSUME IT.**

#### PROMPTS — two systems, and the wrong one is wired

| | system A | system B |
|---|---|---|
| where | `hylla-llm/src/prompts/mod.rs`, 343 LOC | `settings.db` `prompt_templates` (`hylla-settings/src/migrate.rs:76-82`) |
| key | `PromptKind` — node-type × action ✅ | `PRIMARY KEY (node_type, action)` ✅ |
| bodies | **hardcoded `&'static str`**, one version tag `V = "v0.1.0"` | user rows |
| editable | ❌ | FE ✅ (`devserver.rs:527,947,994`; `settings_cmds.rs:264-353`) / **orch MCP ❌** (0 prompt hits across all 35 live tools) |
| **readers on a model path** | **1 of 19** | **ZERO** |

**HYLLA.md's prompt claims are HALF TRUE.** Key shape ✅ and no-generic-fallback ✅
(`PromptError::UnknownNodeType`, test passes). **"Persisted in settings.db" and "editable" are FALSE
in effect** — the table exists, the FE can edit it, and **nothing ever reads it.**
**The only production consumer of any template is `analogy/verdict.rs` using
`PromptKind::AnalogyJudge`** — and it is reachable only via the authless path below. HANDOFF's
long-standing *"zero code prompts reach production"* is CONFIRMED.

**MECHANISM OWED (DL-193 consequence 5):** give `prompt_templates` a reader on the model path, and
decide whether system A becomes the seed-on-first-run DEFAULTS for system B (the obvious shape:
compiled defaults seed the table, the table is what is read, FE + orch MCP edit the table).

#### THE AUTHLESS CONCEPT PATH — the one place Hylla drives a model today
`crates/hylla-mcp/src/tools/concepts.rs:780-782` builds `OpenAiCompat::new` **twice** — `api_key:
None` (`openai_compat.rs:53`) and **no timeouts** (`:49-50`, `TIMEOUT-GUARD-EXEMPT`; doc `:40` reads
*"E8-OWNED, UNBOUNDED — do not use on any new path"*). Note the asymmetry: `embed_algo_id` routes
through `resolve_algo_model` + `build_embed_guard`, while **`judge_model` / `judge_base_url` are RAW
CALLER STRINGS with no config resolution, no guard, no auth.** `hylla_link_corpus` is registered
(authority class `C`) and reachable over MCP, so it can only talk to a local/authless endpoint.
**DL-193 SUPERSEDES this path rather than patching it** — the judge moves onto a spawned agent, which
means `ChatAnalogyJudge<C: ChatModel>` (`analogy/verdict.rs:151`) + `handlers/link.rs` is an **owed
refactor**, not a config fix.

#### ALGO / MODEL TIERING — the mechanism is right, the coverage is one
`models.<algo_id>` — **`algo_id` is a free `&str`, not an enum** (correctly §1-compliant; nothing
hardcoded). Resolver `resolve_algo_model` (`hylla-config/src/models.rs:526`), probe inventory
`algo_probe_keys` (`:713`), nine leaf fields (`MODEL_ENTRY_LEAF_FIELDS`, `:693`): `model`,
`reasoning_effort` (low|medium|high|xhigh), `max_input_tokens`, `max_batch_tokens`,
`max_batch_items`, `embedding_dim`, `tokenizer`, `fallback_policy` (resummarize|split|reject),
`margin`.
**`models.rs:5`'s own doc names `dm_llm`, `summarization`, `concept_extraction` as intended algos —
none is a defined constant, and `rg 'resolve_algo_model(' crates/ | grep -v tests` shows EVERY
production resolution is `embed_content`.** `summarize` / `concept_extract` / `analogy_verdict`:
no constant, no resolution site, no caller. The concept judge bypasses tiering entirely.
**⚠ NODE-TYPE AND ALGO COVERAGE IS BEING MEASURED — see the in-flight probe.** Known so far:
`PromptKind` covers `Code(10)` + `Paper(4)` + `Concept(3)` + `EmbedInput` + `AnalogyJudge` = 19, and
**`document` / `book` / `ebook` axes DO NOT EXIST** though G12's PR1a/b/c requires them. The
developer's standing question — *"even for code there should probably be more than 10 types"* — is
open pending that measurement; `"enum"` currently COLLAPSES into `StructOrClass`, which is at least
one known conflation.

#### WHAT MUST BE BUILT FOR INGESTION TO WORK AS INTENDED (the minimal set)
1. **`hylla-runtime::run`** — the assembly site joining `Engine` + `WorkflowAgentSpawner` + audit.
   Self-named "the D2.5 gap" at `hylla-runtime/src/lib.rs:35-36`. **Prerequisite for everything else
   here**, which is why D2.5 now gates summaries, concepts AND fusion simultaneously.
2. **An algo → harness-profile ROUTE** so an enrichment or concept run selects a declared profile.
   Same `agent_routes` surface DL-188 ruled — but it **must cover hylla-INTERNAL agents**, not only
   workflow agents. That widening is owed and is not in `docs/cascades/d2-5.md` today.
3. **Agent setup per spawn** — RunDir + generated `settings.json` + lagom-gated MCP config + seeded
   agent-protocol skill (SPEC §6.14). The seeding machinery exists in `hylla-harness`
   (`SeededRunDir`, `seed_extra`, `ExtraSeedFile`); **the system prompt / task text comes from
   `AgentRoute.task_text`, whose source is one of DL-188's unruled-then-ruled fields — it binds from
   the prompt registry by node-type × action, which is precisely why the registry must gain a reader.**
4. **`prompt_templates` reader** + the seed-defaults mechanism (above).
5. **`document`/`book`/`ebook` prompt axes** and whatever the node-type measurement says is missing
   for code.
6. **Move the analogy judge off `ChatModel`** onto a spawned agent.

**FALSIFIABLE (DL-193):** a summary or concept verdict produced in production by a `ChatModel` call
rather than a spawned harness agent; a generation path that cannot use a subscription; `hylla-llm`
growing an OAuth arm.

### EMB2 — embeddings on every surface (DL-161) — BLOCKS THE DEMOS

**The invariant is stated in `HYLLA.md` §1 (DL-161) — not restated here.** What follows is
conformance state only.

**PROGRESS 2026-08-09 — the A-chain is DONE; plan + rulings live in `docs/cascades/emb2.md`.**
SHIPPED: **J** (`BoundedEmbedder` newtype — an unbounded client has NO type-level path into
`ContentEmbeddingRuntime`; declared `timeout_ms`/`connect_timeout_ms`; probe EMB2-P proved both fire,
753 ms / 702 ms, with an `ECONNREFUSED` control proving the oracle non-degenerate) · **A-err-core**,
**A-err-payload**, **A-const**, **A-fn-a**, **A-fn-b** (the ONE shared
`resolve_content_embedding_runtime(&Cascade, &Resolved<NonZeroU32>)`) · **F1** (the `hylla_fe_api`
re-export — DL-163: Tauri reaches the seam through it, NEVER a new `app/src-tauri` dep, and
`rg 'hylla-ingest' app/src-tauri/Cargo.toml` must stay ZERO) · **F4-a1** (the three-state
`IngestSummary.embedded` receipt).
**REMAINING: C(part) · F2 · F3(part) · F4(part) · H · Z, plus `SF1b`.**
**B and D are NOT remaining — `emb2.md:199`/`:201` mark both SUPERSEDED by DL-239 and replanned into
`docs/cascades/10-2026-08-26-mcp-vector/`.** ⚠ **AND NONE OF THIS BLOCKS A DEMO** — see §0-DEMOS, where
the circular EMB2-blocks-the-demos claim is refuted by execution.
**⚠ THE NEXT SENTENCE IS SUPERSEDED BY A DEVELOPER RULING LATER IN THIS SAME SECTION: "THERE IS NO
UNIVERSAL CLI REJECT AND THERE WILL NOT BE ONE" (dev-ruled 2026-08-29), which `grep -n` locates —
deliberately NOT cited by line, because line citations in this file drift and one just did.** A developer ruling outranks
this paragraph; do NOT plan the unit it describes.
**C IS PART-LANDED, AND THE UNLANDED HALF IS STILL A BLOCKER.** LANDED: the ingest-path reject
(`hylla-ingest/src/pipeline.rs:1125-1129`, `IngestError::MissingEmbeddingDeclaration` on eligible
content, before any write) and `hylla serve`'s refusal of an undeclared corpus width before it
serves a byte (`hylla-cli/src/cmd/serve.rs:141-146`, `ContentRuntimeError::CorpusWidthUnresolved`).
NOT LANDED AND CONTESTED — the UNIVERSAL-CLI half: `resolve_embed_content_dim` returns `Option`
(`hylla-cli/src/cmd/common.rs:214-225`) DELIBERATELY, and `open_storage` (`:356-361`) does NOT
discard the width — it routes through `open_corpus_with_cascade` (`:340`) to that same resolver.
Whether the universal half should be built at all is an OPEN FORK; see the ruling request in the
MEASURED CODE DEFECTS block above before planning against it.
**⚠ The F4 SUB-node ids
(`F4-a1`/`F4-a2`/`F4-P`/`F4-b`) come from the F4 sub-planner's output, and only `F4-b` was written
back into `docs/cascades/emb2.md`. The other three are UNRESOLVABLE from the plan of record — a
reader cannot locate them.** Re-derive F4's decomposition before dispatching it, or write the
sub-plan into `emb2.md` first. Same applies to EMB2-C's ten children (`C1a`…`C7`, `C-audit`), which
live only in a planner report.

**⚠ CASCADE EDGES IN `emb2.md` WERE BACKWARDS THREE TIMES, each written by reasoning about
conceptual dependency instead of enumerating callers.** `open_corpus_storage` returns only storage,
so `F4-b`'s arity flip cannot compile until `F2-w` has plumbed the runtime into `main`.
**AUTHORITATIVE EDGES: `F2-r → F2-w → F4-b` and `F3-r → F4-b`**, with `F4-b` `blocked_by
{F1, F2-w, F3-r}`. `emb2.md` carries the corrected form — the table rows at `emb2.md:144-146` and
the prose at `:373-378`. **Re-derive both anchors before acting: this sentence has pointed at the
wrong bytes twice.**

**⚠ ALL THREE EMB2 SUB-PLANS THAT REACHED QA WERE REFUTED (DL-191) — B, C, F4, F2/F3 must be RE-CUT,
not patched.** The shared cause was ONE missing shared abstraction: §2.2.1 listed S1-S7 and never
listed a TEST SUBSTRATE, so three planners each invented a private answer. **`SF1a` has SHIPPED**
(`hylla-test-support/src/fixture_server.rs:28`); **`SF1b` REMAINS OWED** (DL-190).

**ROW VERIFICATION — the settled oracle (DL-192):**
`Storage::vector().top_k(&vec![0.0; dim], NonZeroU32::MAX, scope)` → `hits.len()`.
- **`NonZeroU32::MAX`, NOT `u32::MAX`** — `hylla-storage/src/traits.rs:2352` declares `k: NonZeroU32`
  and the `u32` form does not typecheck.
- **`k` must EXCEED the expected row count.** `k=1` returns 1 on a 2-row table — a SILENT CAP. The
  `k=1` call at `embedding_pipeline.rs:182-197` is a smoke query, **never a count oracle.**
`count(*)`/`count(rowid)` stay banned: the external-`sqlite3` misplan is **ANALYZE-state-dependent**
(same corpus, `count(*)=0` before `ANALYZE`, `=2` after, identical `EXPLAIN QUERY PLAN`).
**⚠ `top_k` is only an exact count because `fetch_k = total`, and that global pool is REQUIRED for
correctness, not merely slow (DL-201, executed).** `vector_top_k` ranks globally and applies the
scope filter afterwards, so narrowing `fetch_k` to a scoped `COUNT` silently under-returns —
measured 0 hits where the true scoped top-2 is 2. **The oracle and the O(N) cost stand together
until per-scope partial ANN indexes land**; a perf fix that keeps a global `fetch_k` leaves the
oracle valid.

**⚠ DL-193 CHANGES WHAT DEMO B NEEDS — read GENERATION ARCHITECTURE above before scoping papers.**
D2.5 is the critical path for summaries, concepts AND fusion at once.

- **RESOLVED (dev-ruled 2026-08-29): THERE IS NO UNIVERSAL CLI REJECT AND THERE WILL NOT BE ONE.**
  Enforcement belongs WHERE CONTENT GETS EMBEDDED — ingest today, optionally GDD summaries and kanban
  items later. Most Hylla actions have nothing to do with embeddings: demanding a declaration before
  a read command would lock a user out of `hylla skill` over a corpus that is legitimately
  vector-less. The former "DEV-RULED: the reject is UNIVERSAL across `hylla-cli`" line was never
  ratified by any DL and is STRUCK.
  **What was MEASURED, kept because it is the evidence:** `skill` and `retraction` do NOT bypass
  anything — `open_storage`
  (`common.rs:356-361`) calls `open_corpus_with_cascade` (`:340`) which calls
  `resolve_embed_content_dim` (`:345`). One path, one tolerance; the "second, laxer opener" this
  block described does not exist. `skill` publishes nothing; `retraction` publishes only
  `Ineligible(NoContent)` nodes. And the tolerance is load-bearing: `ingest.rs:262-279` states in
  production bytes that refusing on absence "would reject the contentless ingest DL-161 explicitly
  permits," moving enforcement off the only oracle that can see the eligible count
  (`pipeline.rs:1126-1128`). **A universal reject would NOT redden
  `vectorless_eligible_free_candidate_publishes_without_vectors` (`pipeline.rs:2677`)** — that test
  constructs `IngestPipeline::new(..., None, ...)` directly at `:2687` and never reaches CLI
  resolution, so the library behaviour stays GREEN while becoming unreachable THROUGH the CLI. The
  cost is a reachability loss no test can see, which is worse than a red test, not better.
  **THE FORK:** ratify the universal reject and accept that DL-161's contentless carve-out narrows,
  or ratify that enforcement stays at the eligible-content oracle and strike the universal-reject
  claim. Do not build either half until one is chosen.
- **MCP, devserver and Tauri all attach a runtime.** MCP holds it as a NON-optional server field
  (`hylla-mcp/src/lib.rs:333`) that the constructor REQUIRES (`:472-477`) and clones onto every
  ingest pipeline (`tools/ingest.rs:640-641`), so a server that cannot resolve one never builds.
  `code_only_pipeline` takes `content_embedding` as a REQUIRED parameter
  (`hylla-ingest/src/code_only.rs:85-93`) — a code-only host cannot express the omission implicitly;
  the devserver passes a resolved runtime (`hylla-fe-api/src/bin/devserver.rs:507-510`) and Tauri
  passes the resolve RESULT including its error (`app/src-tauri/src/hylla.rs:323-331`), which
  `LiveFeApi` keeps distinct from `NotDeclared` and refuses before any write (`fe-api/src/api.rs:531-537`).
  **The ONE remaining production `content_embedding: None` is the builder default in
  `IngestPipeline::from_shared` (`hylla-ingest/src/pipeline.rs:515`)**, and the pipeline guard
  (`pipeline.rs:1125-1129`) converts it to `IngestError::MissingEmbeddingDeclaration` whenever the
  built ChangeSet carries eligible content. `code_only.rs:89`'s `None` is the **DOC LOADER**, NOT the
  runtime — an acceptance grep that counts it reads as already-satisfied and catches nothing.
- **The concept path cannot authenticate:** `hylla-mcp/src/tools/concepts.rs:780-782` constructs an
  AUTHLESS `OpenAiCompat::new` for both embedder and chat.
- **openai-compat timeouts — the adapter HAS the capability; the defect is narrow.**
  THREE public ctors: `new` (`:47`) and `with_api_key` (`:64`) call `Client::new()` at `:50`
  and `:71` and are marked **`E8-OWNED, UNBOUNDED — do not use on any new path`**; **`bounded` (`:88`)
  sets BOTH** via `Client::builder().timeout(..).connect_timeout(..)` (`:95-97`) and is the ONLY ctor
  that can mint a `BoundedEmbedder`. **The live defect:** `concepts.rs:780-782`
  still calls the unbounded `new`. Values are DECLARED
  (`providers.<p>.timeout_ms`/`connect_timeout_ms`, fail-loud when absent) — a hardcoded default
  would itself be a silent cap.
- Dev/e2e embedding route: `providers.openrouter` + `models.embed_content =
  "openrouter/openai/text-embedding-3-small"`, 1536-dim. `split_provider_model` splits on the FIRST
  slash only. OpenAI-direct is an equivalent route.

### Community — TWO units, not a rename (DL-160)

- **(A) RENAME — ✅ DONE, `ConceptGroup` ratified (DL-173).** All SEVEN identifiers converged, clean
  break, ZERO aliases: the Rust type (`analytics/concept_group.rs:41`), both `get_*` fns (`:70`,
  `:97`), the module filename, the MCP wire name (`tools/analytics.rs:248`), and both FE-API fields
  (`dto.rs:307` `concept_groups`, `:220` `include_concept_groups`). Node table and fork rulings:
  `docs/cascades/cg-rename.md`; baseline `docs/evidence/CGRENAME_BASELINE.txt`.
  **Do NOT read this as parity achieved — see (B).**
- **(B) ADD genuine imports-weighted topological community detection.** Graphify produces several
  hundred communities, a large fraction spanning multiple files; **Hylla has ZERO** — no
  Louvain/Leiden/modularity/Infomap/SBM code exists anywhere. **Rename alone does not satisfy
  graphify parity.** **RE-DERIVE the community numbers from `graphify-out/graph.json` immediately
  before use; they drift every rebuild.** **Do NOT over-read the cross-file figure:** it proves only
  that the clusters are not file-local — it does NOT prove containment edges failed to drive the
  clustering. An edge-ablation comparison is required before making that claim in any paper.
- **ALL FOUR RULINGS ARE CLOSED (DL-173). Unit B is blocked on BUILD EFFORT ONLY — no developer
  input is outstanding.** R1: imports-weighted, containment low/zero weight (DL-149). **R2: the FLOW
  objective — Infomap / map equation**, because R1 made the edge set a genuine flow graph.
  **KNOWN COST: Infomap's Rust availability is bad (404 repo / alpha-only), so this likely means FFI
  or from-scratch — size the unit accordingly.** **R3: statistical significance is NOT load-bearing
  for MVP** — ship without it and state the limitation honestly in any paper; SBM to the roadmap.
  **R4: CPM's γ is a DECLARED setting, fail-loud when absent** (largely moot under Infomap, ratified
  so it cannot be assumed either way).
- **STILL MUST NOT be renamed — verified untouched by sha256, not just by count:**
  `app/src/features/graph/spike/{generateGraph.ts,GraphSpike.tsx}` (synthetic clusters, correct
  network-science usage), `app/src/features/graph/sigmaSettings.ts`,
  `app/src/settings/sections/ModelsSection.tsx` (the `mlx-community/…` HF org name), `README.md`,
  `docs/PLATFORM_VISION.md` (PROTECTED), `docs/DEFERRED.md`, `docs/archive/BAKEOFF.md` (dated
  measurement — rewriting it would falsify its provenance). graphify's own `get_community` is a
  DIFFERENT PRODUCT, out of scope.
- **Re-adding the old wire name is structurally rejected**, not merely undocumented:
  `crates/hylla-mcp/src/registry.rs:623-660` holds an EXHAUSTIVE PINNED wire-name map asserted with
  `assert_eq!(REGISTRY.len(), expected.len())`, so an extra alias fails on the length assert alone.
  **Remaining item is ADVISORY only:** `crates/hylla-mcp/src/lib.rs:816-819` attributes old-name
  absence to router/registry parity alone; the comment should cite the pinned registry map and the
  doc-drift test instead, because parity by itself genuinely cannot exclude dual registration.

## 3. MVP ACCEPTANCE — three e2e demos (DL-159)

**MVP feature-complete = every unit below closed, AND G12 passed, AND the three DL-159 demos
completed.** G12's full definition is `HYLLA.md` §3 "G12 fresh-dogfood acceptance" — the rebuilt
`SPEC.md` does not mention G12 at all (`grep -n G12 SPEC.md` = zero), which is correct: G12 is an
acceptance process, not a product invariant, and it belongs in the execution authority. The demos run through REAL Hylla workflows on REAL data, graded by the
research bar. **Every pipeline is a WORKFLOW, never compiled in.** §2 above lists PRIORITY DELTAS and
is NOT the prerequisite set — this table is.

**19 OPEN UNITS**, verbatim from the source table's 36 rows (15 labelled landed; `ICKPT` and
`E4C-1B0F` are byte-verified landed despite their labels and are dropped here).
**NONE of the 19 below is status-verified against real code** — each carries the status its author
last wrote, and must be re-derived before it is acted on.

```toon
open_units[19]{unit,status,dependency_or_gate}:
  MCPID,PENDING,"DL-137: crates/hylla-mcp never overrides rmcp's default get_info/server_info (rmcp handler/server.rs:389-391 returns ServerInfo::default(), name/version from CARGO_CRATE_NAME/CARGO_PKG_VERSION), so Hylla's MCP server advertises itself to EVERY client as `rmcp` 2.1.0 instead of `hylla`. Byte-confirmed: no get_info/server_info/ServerInfo in hylla-mcp/src. Small bounded fix; affects client-visible identity and any harness/telemetry keyed on serverInfo. Not protocol-version related. TWO further facts belong on this row: (a) there is no `get_info`, therefore NO server `instructions` — and MCP client-side tool laziness is already on by default, so under deferral the instructions plus tool NAMES are all the model sees; (b) the pin is `rmcp = 2.1` (`Cargo.toml:66`) and the latest stable line is 3.x, a FULL MAJOR behind. The 3.x `stateless` changes are Streamable-HTTP/client-lifecycle and do NOT apply — we are stdio on `serve()`. What DOES hit us is MRTR: `call_tool` is HAND-WRITTEN (`crates/hylla-mcp/src/lib.rs:696`) to close the tool-identity gate. Blast radius is 24 files referencing rmcp, 16 of them in `hylla-mcp`, carrying 38 `#[tool(` sites. `lagom` has ZERO rmcp — no lockstep bump needed"
  ICKPT-M,PENDING,"migration backstop for the ICKPT-CHK class. ALTER TABLE ADD COLUMN (schema.rs:451-458) can never install a table-level CHECK and SQLite cannot add one to an existing table, so a database created with the permissive CHECK keeps it forever; ingest_checkpoint.rs:121 hydrates before replacement, so ONE malformed row is persistent artifact-level ingest denial. Currently VICTIMLESS: ingest_checkpoints is absent from HEAD and from every commit, so no released/committed corpus carries the old CHECK, and G12 starts from empty current-schema DBs. Required before this table ships in any form that must tolerate pre-fix databases; needs a table-rebuild migration = own RISKY unit with crash-safety analysis"
  SVCHK,PENDING,"schema.rs:127-136 snapshot_versions declares NULL-paired version/scheme in the module doc but carries NO CHECK enforcing it. NOT the 3VL class (no CHECK exists to evaluate NULL) — an absent constraint. Deliberately unfixed: ensure_snapshot_version_scheme_column intentionally leaves legacy rows version-with-NULL-scheme so mapping hydration fails loud (F8). Adding a naive CHECK is a POLICY change and needs a developer ruling, not builder discretion"
  E4C-1,IN_PROGRESS,"d9a007c+dd15911 land typed provider authority + one-pass full model/provider resolution with provenance and no secret read; E4C-1B0 is published and exact-SHA CI-green at 5c0bef94/run 30312882669: one CLI cascade resolves data dirs plus models.embed_content width before shared schema creation/reopen, with wrong-width and missing-dimension probes; E4C-1B1E fixes explicit embedding/enrichment eligibility without excluding contentless doc roots; E4C-1B1R lands reject-capable production embed/events; split integration remains E4C-1B2 after EM2B"
  Em5C,PENDING,"general settings-aware consumer cascade: define and wire the ruled defaults<TOML<settings.db<env precedence for model consumers without letting E4C-1B0 invent a private settings overlay; preserve provenance and fail-loud shadowing; separately capped because the settings consumer substrate is not landed"
  Em5K,PENDING,"hylla-config prefix/key-enumeration or equivalent typed presence API so an empty or unknown-only models.embed_content table cannot be mistaken for true absence; fail loud on unknown model leaves; required before full model-config acceptance, separately capped from the two-file E4C-1B0 bootstrap"
  E7b,IN_PROGRESS,"E7b-1 de8b732 lands exact ConceptMutation CAS substrate; d6d178e routes production expresses through fresh-anchor CAS and proves real two-handle submit-vs-prune exclusion; DL-120 approves a typed atomic multi-scope concept transaction; E7b-2B1 storage primitive then E7b-2B2 handler/lowering remain"
  E7c,PENDING,"strictly after E7b; wm inventory lock + authority funnels"
  FE3d,PENDING,"strictly after FE3c; remove Sigma because Cosmos supersedes it, then measure the actual size delta + explicitly rebaseline the goal (test seam moved to FE3b-B so FE3b can be green)"
  EM2B,PENDING,"atomic branch-pinned split ChangeSet"
  Q4,PENDING,"CLI feature matrix + slim-sidecar rebaseline"
  PR1a,PENDING,"DL-114: M0 effective-prompt authority/provenance + non-concept code/document/paper production wiring; RISKY, <=4 files"
  PR1b,PENDING,"strictly after PR1a: persisted paper/book/ebook kind + real PDF/EPUB routing and prompt selection. MEASURED: .epub IS routed to the doc pipeline (router.rs:22 DOC_ONLY_EXTENSIONS) and there is NO epub loader — PdfiumDocLoader is the only DocLoader in the tree, so every .epub is a live trap. Two ordinary PDF tests return early as PASS when Pdfium is absent; RISKY slices, <=4 files each"
  PR1c,PENDING,"strictly after PR1a; CS1 prerequisite satisfied: sense-safe concept taxonomy/wiring/provenance; RISKY, <=4 files"
  WF5C,PENDING,"generated native Codex profile/tool-inventory pin + forbidden built-in shell/file/git absence proof + deterministic canary/evidence composition; NCA exclusively owns durable server-side MCP run/call lifecycle; headless codex is forbidden; RISKY slices, <=4 files; before G12"
  E8,PENDING,"after pending E7c; E6/CS1/R7 workflow hosting/provider authority landed; serialize behind E4C-1/Q4 on hylla-cli/src/cmd/ingest.rs; current link path remains caller-authored, slug-reconstructing, authless, without check_write, and has no standing trigger; E8 owns exact-ID/provider-authorized prefilter/verdict/link conversion plus write funnel"
  WFAUTH,IN_PROGRESS,"WFAUTH-1 465009b3 is pushed/CI-green: serve binds exact session/shadow identity and fails partial/hollow authority before startup; WFAUTH-2 upstream argv materialization → WFAUTH-3 pair-shaped pinning → G12b projection parity remain; 94063623/run 30240558977 green"
  NCA,IN_PROGRESS,"NCA-1 cc62e715 is pushed/CI-green: no-DDL durable Running/Pending lifecycle, BEGIN IMMEDIATE gapless sequence allocation, exact finalization, typed malformed-state rejection, orphan-promotion compatibility; NCA-2 interceptor → NCA-3 serve/stdio lifecycle → NCA-4 stale-session reporting remain; 94063623/run 30240558977 green"
  GPAR,IN_PROGRESS,"stats/shortest-path/god-nodes/community membership/FTS cursor are landed; GPAR-PRE owns real community summaries, raw graph-nav work bound, token-budget contract, post-E4 production hybrid query/blend, and later nav shape; G12-GPAR-PROOF runs inside the mandatory G12 stop on its fresh corpus, never as a prerequisite to creating that corpus"
```

- **CODE** — a real Python lib → recursive transitive dependency closure to LEVEL 0 → a REAL
  previously-unreported vulnerability, confirmed by STATIC + DYNAMIC + RUNTIME. Multi-agent consensus
  is a PREFILTER, never confirmation.
- **PAPERS** — 15-20 disparate papers (~50-60% math) → concept nodes → a fusion workflow finds a
  connection that is NOVEL (in no source paper's references), confirmed by MULTIPLE models.
- **GRAPHIFY PARITY AND BETTER** — same corpus. Requires Community unit (B), not just the rename.
  Graphify has no embedding/vector backend at all (probed at 0.9.32: token-seeded BFS/DFS query), so
  vector search is where we pass it.

**Research bar (so the loop can END):** strongest candidate → verify HARD → complete reproducibility
package → confidence label (**proven / strong / unconfirmed**). **A rigorous negative is a valid
outcome and a paper.** Track every call: model · thinking level · prompt source+hash+version ·
provider/model IDs · corpus hash · seed · date · exact command · provenance → `audit.db`.
**Reproducibility IS the deliverable.** All thinking runs through a harness on OAUTH, never an API
key; embeddings are the only paid call. **NO BUDGET CEILING.**

**Prompts FIRST**, per node-TYPE × action. Wipe and re-ingest freely — free pre-MVP (DL-158).

## 4. VERIFIED LIVE DEFECTS

1. **RESOLVED — GDD code editing is reachable, and the registry has an operator door.**
   `hylla lsp {list,add,remove}` SHIPS: `crates/hylla-cli/src/cmd/mod.rs:87` (`Lsp(lsp::LspArgs)`),
   dispatched `:169`, `LspAction` at `cmd/lsp.rs:30-59`, and `SettingsDb::lsp_set` has a PRODUCTION
   caller at `cmd/lsp.rs:138` (definition `crates/hylla-settings/src/lsp.rs:63`). **The verb is
   `add`, not `set`.** `lsp_gate` (`hylla-mcp/src/tools/gdd.rs:3740`) refuses only an UNREGISTERED
   code language (`:3759-3761`) and exempts non-Code grammar classes (`:3742`), so registering a
   server LIFTS it — locked by `crates/hylla-cli/tests/lsp_gate_lifts_e2e.rs`. Deletes are exempt
   (`:3734-3735`). The `cmd/` inventory that supported the old claim was also incomplete: it omitted
   `capability.rs` and `lsp.rs`, both present.
2. **Prompt templates are WRITE-ONLY w.r.t. generation.** The `hylla-llm` registry is consumed outside
   its crate by exactly ONE file (`hylla-concept/src/analogy/verdict.rs`), and
   `EnrichmentContextOutput` (`hylla-mcp/src/tools/enrich.rs:263-285`) has NO prompt field, so an
   agent-driven enrichment run has no channel to receive a template.
3. **The prompt registry is keyed on a vocabulary structural ingest ALMOST never emits.**
   `hylla-ingest/src/builder/code.rs:700` mints `format!("code.{}", block.kind)` — the RAW grammar kind
   (`code.function_item`, `code.struct_item`, `code.method_definition`).
   `CodeBlockKind::from_bage_kind` (`hylla-llm/src/prompts/mod.rs:79-93`) expects a NORMALIZED taxonomy
   and returns **`PromptError::UnknownNodeType`** (`:96`) otherwise — note the token
   `prompt-unregistered` **does not exist in the codebase**. **MEASURED on the 182,801-node corpus:
   952 nodes resolve — 949 `code.File` (a hardcoded literal, `code.rs:656`) plus 3 `code.class`
   (TypeScript anonymous class expressions). Every other declaration in every language fails.** Not a
   mapping patch: grammar kinds are per-language and unbounded. `code.rs:1004` shows TIER-2 already uses
   canonical `code.{family}`; tier-1 never adopted it. **Re-ingest IS required, but NOT because decl
   ids carry kind — they do not.** `registry.SlotAnchor` ids embed it (`code.rs:532`:
   `format!("#{kind}-{ordinal}")`, 115,094 of 182,801 rows) and slug resolution groups on
   `(parent, kind)` (`code.rs:255`). **PR1a is BLOCKING.** Fix direction: a DECLARED kind→prompt-key
   mapping in settings.db, user-editable, fail-loud on unmapped — never a compiled-in canonical enum
   (§1), and never normalizing `NodeCore.kind` (breaks the XH2 import allowlist
   `IMPORTABLE_DECL_KINDS`, which is keyed on raw kinds).
4. **`hylla serve` with no authority tuple binds UNRESTRICTED** —
   `crates/hylla-cli/src/cmd/serve.rs:131` `ScopeBinding::unrestricted().with_authority(authority)`.
5. **RESOLVED — the subagent git gate no longer falls to a wrapper.** `WRAPPER_GRAMMARS`
   (`.claude/hooks/subagent_gate.py:1348`) holds `command`, `builtin`, `exec`, `nohup`, `time`
   and more, and `_effective_cmd_index` (`:1555`) unwraps them before the command word is
   read, so `command git commit` is DENIED; `xargs`, `sudo` and `doas` are `REFUSED_WRAPPERS`
   (`:1378`). A separate and larger change replaced the
   interpreter DENYLIST with the `CONFINED_TOOLS` ALLOWLIST (`:532`, enforced `:1225`), which refuses what it has
   never heard of — `python3.13`, `perl5.34`, `ruby2.7` and `busybox` all deny now, and a name
   set could never have covered them. **FIVE OTHER BYPASSES WERE MEASURED; FOUR ARE NOW CLOSED**
   — `TG-F3` dash-leading redirect targets, `TG-F4` command substitution hiding
   `git push`, `TG-F5` compound syntax walking past the git rule, and `TG-F6` node records writable
   as `.JSON` on this case-insensitive volume or through a symlink, are all `complete`.
   **`TG-F7`, the silent fail-open on an undecodable payload, is `pending` and is the one that
   remains**, so orchestrator-only-git rests on the gate for every closed case and still rests on
   persona prose plus the tool-call audit for `TG-F7` alone.
   skips only `ENV_ASSIGN` tokens then takes `os.path.basename(tokens[i])`, and `:103` compares
   `cmd != "git"` — so `git commit` is denied but **`command git commit` passes**. Re-verified live
   2026-08-08 (positive control: a plain `git branch -a --contains` WAS denied, proving the gate is
   active). **Fix: resolve wrapper builtins (`command`, `builtin`, `env`, `nohup`, `xargs`, `sh -c`)
   before matching.** Orchestrator-only-git currently rests on persona prose plus the tool-call audit,
   not on the gate.
6. **Duplicated-vocabulary class — three confirmed instances**, the recurring defect shape:
   two `HarnessProfile` types · the prompt-key mismatch (#3) · two `FallbackPolicy` enums
   (`hylla-config/src/models.rs:165` vs `hylla-llm/src/fallback.rs:65`).
7. **Hand-written port forwarders.** `rg "impl Storage for" crates/` returns 13 hits, **3 of them
   rustdoc prose. There are 10 real impls:** one adapter (`hylla-storage-libsql/src/lib.rs:1060`), two
   PRODUCTION forwarding newtypes (`hylla-mcp/src/tools/ingest.rs:148` `StorageAdapter`,
   `hylla-mcp/src/tools/skill.rs:155` `CommittedOnlyReads`), and seven test-side. **Every `Storage`
   trait growth, CLASSIFY which impls promise transparent delegation — **do NOT mechanically update
   all ten.** `StorageAdapter` IS a transparent forwarder; `CommittedOnlyReads`
   (`hylla-mcp/src/tools/skill.rs:147-150`) DELIBERATELY lets non-read methods inherit fail-loud
   defaults, and `DefaultOnlyStore` deliberately tests those defaults. A missed *transparent* forwarder
   silently inherits a fail-loud default; a deliberate non-forwarder must not be "fixed".
   **FIX DIRECTION NEEDS A DEVELOPER RULING:** (i) a blanket
   `impl<T: Deref<Target = dyn Storage>> Storage for T` or a delegating macro; (ii) give the checkpoint
   methods NO default body so the compiler forces every impl to decide; (iii) extend
   `storage_contract_suite` to cover the checkpoint surface. **(ii) + (iii) together would have made
   ICKPT impossible.**
   **MANDATORY SWEEP, before the next implementation wave:** audit transparent port forwarders ·
   duplicated CAS/ABA/refusal semantics · duplicated vocabularies (three confirmed, item 6) ·
   fixtures modelling an assumed contract rather than the real producer's output. Report `file:line`
   findings; do not fix silently.
8. **PROVENANCE CORRUPTION — agent-produced `expresses` edges are stamped `human-curated`.**
   `hylla-concept/src/handlers/submit.rs:550-558` stamps them `human-curated` with confidence `1.0`,
   on an AGENT-facing MCP tool. `algo_provenance_allowlist=[human-curated]` is as
   the filter for consumers that trust only human-curated edges — **that filter is DEFEATED and
   returns every LLM-extracted edge.** Correct the provenance before any consumer may trust it.
9. **Stale pre-DL-116 identity contracts in source docs.** `hylla-concept/src/slug.rs:1-21` still
   asserts one-global-physical-node-per-slug and "the exclusive cross-artifact join key", contradicting
   `sense.rs:1-5`'s exact sense identity; `hylla-mcp/src/tools/analytics.rs:389-404` still describes
   one-per-slug metadata. Reconcile both with exact sense identity.
10. **Concept residuals, compact:** `Concept.domain` is never persisted (cross-domain analogy depends
    on the caller re-supplying it) · `handlers/link.rs:242-246` `stream.next()` silently picks first ·
    `has_physical_history` does a full-corpus scan per call (`handlers/resolve.rs:387-401`) · `Registry::load`
    rematerializes the whole registry per resolve (`handlers/resolve.rs:224-225`) · duplicate submission
    `node_ids` can mint duplicate edge intents · blank legacy summaries silently degrade the ambiguity
    payload · `refine.rs` is inert weight (YAGNI).
11. **F1 concept-graph corruption — partially closed.** The self-loop arm is CLOSED (`8cb2a9a3` shipped
   `EdgeError::SelfLoop`, `hylla-model/src/edge.rs:182`, rejection at `:269-274`, allowing only
   `depends_on`/`calls`). **Still open, droplets B + C:** the slug collapse
   (`hylla-concept/src/handlers/link.rs:117` `by_slug` last-wins; `:213-225` `ordered_ids` rebuilding a
   legacy `__corpus__@concepts/<slug>` id via `ConceptSlug::from_raw`, making opaque `sense/<uuid>`
   senses structurally unreachable) and the missing write-side endpoint-existence check
   (`hylla-storage-libsql/src/apply.rs:1801`: endpoint existence stays "READ-SIDE-DEFENDED").
12. **`.codex/hylla-researcher.toml:4` sets a RELATIVE, cwd-resolved `data_dir`.** An absent corpus is
   SILENTLY AUTO-CREATED empty instead of failing loud. Both current launchers compensate by accident
   (`.mcp.json:17` via `HYLLA_DATA_DIR`; `.codex/config.toml` via cwd), so it is latent, not active.
   **Fix: absolute `data_dir`, plus a fail-loud distinction at serve startup between "corpus absent"
   and "corpus present but empty".**
13. **UNEXPLAINED — a recorded SHA-256 does not match.** `docs/MVP_DECISIONS_LOG.md:3374-3375` says the
    isolated researcher corpus "remains byte-identical at `5fdcd59e…`". Re-measured 2026-08-08: corpus
    `4364df1a…`, settings `7d37c79f…`. Neither matches. Stale record or a different file — not chased.
14. **ICKPT landed ahead of its ruling.** It adds `apply_ingest_candidate`
    (`hylla-storage/src/traits.rs:1468`) and `finalize_ingest_candidate` (`:1481`) as trait-level write
    entrypoints where HYLLA.md §1 enumerates `apply` + `apply_cas` + `promote_working` exhaustively,
    and REPLACES the ratified structural-ingest crash-recovery model — zero `journal` references remain
    in `pipeline.rs`. **No developer ruling; the code is committed and pushed.**
16. **The `agent_record` sink stores tool payloads UNREDACTED** at the BARE-ROOT
    `.claude/agent-records/` (mode `0600`, ids path-sanitized). Add redaction + retention before
    relying on it; keep it out of any archive that leaves the machine. Append atomicity is
    best-effort — a malformed line is a RECORDING GAP and must fail closed.
17. **The audit hook has a two-mode failure the error log does not distinguish.** Counters are LIVE:
    at a 2026-08-08 snapshot, 189 `transcript_unresolved` lines in
    `.claude/hooks/agent_audit_errors.log` against 212 `.toon` audits in `.claude/agent-audits/`. The
    hook succeeds at `SubagentStop` and fails a benign `PostToolUse` race (background agents return
    before the transcript is written). **A real miss is currently indistinguishable from that race.**

## 4b. CONFORMANCE DEFECTS AGAINST `HYLLA.md` §1 — the hardcodes-nothing inventory

Moved here from `HYLLA.md` §1 by the DL-203 restructure. **§1 states what Hylla MUST be; this list
is what the implementation actually does.** Each entry is a compiled decision a user cannot override
by declaration, which is the first rule's exact prohibition. **Treat every `file:line` as a hint to
RE-DERIVE** — these were verified 2026-08-09 and code has moved since. Collectively they are code-plan
item 7 (`compiled policy → definitions`).

| # | compiled thing | where | why it violates §1 |
|---|---|---|---|
| 1 | closed `HarnessKind` | `hylla-harness/src/adapters/mod.rs` | a new harness needs a recompile |
| 2 | default-profile CONSTRUCTORS, set A | `hylla-harness/src/defaults.rs` | defaults must ship as editable definition files |
| 3 | default-profile CONSTRUCTORS, set B | `hylla-settings/src/harness.rs:416 default_profiles()`, seeded `:253` | a SECOND compiled set, distinct from #2 |
| 4 | `Judge` / `Fusion` as `Node` variants | `hylla-workflow/def.rs:114`, `:122`; matched `engine.rs:960`, `:964` | must be composed DEFINITIONS; **zero definition assets exist anywhere in `packaging/` or `hylla-settings`** |
| 5 | closed `HookKind` (3 variants) | `hylla-workflow/hooks.rs:71-77` | must be an OPEN registry supplied by the definition |
| 6 | 14-value MAST `FailureMode` | `hylla-workflow/audit_agent.rs:92` | MAST is our DEFAULT taxonomy, not the only one |
| 7 | `HookLimits` sandbox caps unreachable by declaration | `hylla-workflow/hooks.rs:124-131` (8 MiB / 256 KiB / 5M ops / 1 MiB / 1 s); no `Serialize`/`Deserialize`, `def.rs` never mentions it, `engine.rs:1084` hardcodes `HookLimits::default()` | the `hooks.rs:95-97` docstring "callers tune per workflow" is FALSE |
| 8 | paper-chunk bounds unreachable | `hylla-ingest/src/builder/chunk.rs:59-67` (500/1000 chars); hylla-config has ZERO `doc.chunk.*` keys — all six mentions are rustdoc inside `hylla-ingest`; `DocLoadBuilder::with_params` (`hylla-ingest/src/builder/docload.rs:113`) has zero callers of ANY kind, production or test, and `runner.rs:164` builds through `DocLoadBuilder::new` without ever chaining it. ⚠ `chunk.rs:60-62` rustdoc asserts these defaults match "the `doc.chunk.*` config defaults layer" — that layer does not exist, so the claim is false. | a user cannot declare chunk size |
| 9 | PDF gate caps resolved then DISCARDED | `hylla-config::resolve_pdf_gate_caps` (`pdf_gate.rs:111`) has zero PRODUCTION callers — all eight are inside its own `#[cfg(test)] mod tests` (`:123`) and the sole non-test reference is the re-export at `lib.rs:41`; sole real call site `hylla-doc/src/loader.rs:172` passes `PdfGateCaps::default()`. **`PDF_GATE_DEFAULTS_TOML` has NO PRODUCTION `Layer::defaults` PUSH AT ALL** — the only push in the tree is inside `#[cfg(test)] mod tests` (pushed `pdf_gate.rs:130`); the production folds carry WEIGHTS and EMBED_BATCH only (`hylla-cli/src/cmd/common.rs:74,:76`). The declaration is not merely unread; it never enters a production cascade. ⚠ **TWO DISTINCT `PdfGateCaps` TYPES** — `hylla_config`'s (`pdf_gate.rs:58`, over `Resolved<u64>`) and `hylla_doc::gate`'s (`gate.rs:72`) — so the fix is a FALLIBLE MAPPING, not a hand-off. | a declared cap is SILENTLY replaced by the compiled constant — worse than not offering the key. **This is the cautionary case DL-233 rules against: the optional-builder shape makes an unwired declaration the DEFAULT outcome, not the unlucky one.** |
| 10 | `DEFAULT_DENY_TOOLS` as compiled constants | `adapters/claude.rs:38` `[&str; 5]` = `Bash, Read, Edit, Write, NotebookEdit`, stamped `:88`; `adapters/omp.rs:60` `[&str; 12]` = `bash, edit, write, ast_edit, memory_edit, eval, browser, task, generate_image, github, debug, checkpoint`. **`workflow` is in NEITHER list** — it was the developer's motivating EXAMPLE, never shipped state. | DL-197 ruled the denylist CORRECT and WANTED; it must still ship as a user-editable DEFINITION |
| 11 | `MAX_NESTING = 3` | `hylla-workflow/src/validate.rs:20` | REJECTS a user-declared workflow four levels deep. No config key, no serde field, no override — a compiled limit on what a user may DECLARE |
| 12 | audit retention `DEFAULT_RETENTION_DAYS = 30` | `hylla-audit` | caller-supplied with no hylla-config key, so §1's "settable retention window" is settable only by an API with no production caller |
| 13 | per-model thresholds have no file or env layer | reach `ThresholdTable::from_toml` ONLY as a raw `thresholds_toml` string over the MCP wire — `hylla-mcp/src/tools/concepts.rs:391`, `:769` | no provenance; hylla-config is not the sole config reader on that path |
| 14 | `DEFAULT_EVIDENCE_BYTES` | `hylla-workflow/fusion/mod.rs:49` | **serde-derivability is NOT reachability.** `FusionConfig` derives `Serialize`/`Deserialize` with `#[serde(default)]`, so the value is REPRESENTABLE — but no definition asset exists and `fusion::fuse` has zero PRODUCTION callers, so nothing ever loads a user-supplied `FusionConfig`. Truncation being LOGGED is the only thing keeping it out of the silent-coercion class. |
| 16 | **NO DEFAULT PROMPT DEFINITIONS SHIP AT ALL** — a freshly migrated `prompt_templates` is EMPTY, so every summary/concept prompt is `PromptNotFound` until a user authors one by hand | `hylla-settings/src/migrate.rs:77-83` (DDL, **PK `(node_type, action)` with NO profile column**); the only `INSERT` in the tree is `prompt.rs:42` inside `prompt_upsert`; miss → `PromptNotFound` `prompt.rs:82` | §1 requires our defaults ship as **downloadable, user-editable DEFINITIONS**. Shipping NONE is the mirror of shipping compiled ones: the user has nothing to edit and no working default. **Fail-loud-on-miss is CORRECT and is not the defect** — the defect is that no definition asset exists to seed from. **RULED 2026-09-02 (orchestrator, on `D25-S0`): this is NOT D25's to fix and D25 must NOT seed**, because the PK is behind DL-253's node-TYPE × ACTION × **PROFILE** key, so any row seeded today is written against a superseded key and rewritten at the profile-column migration. **OWED against the profile-axis work, not against D2.5.** A seeding node that INSERTs compiled bodies would itself be a §1 violation, so the fix must be a definition ASSET plus a loader, never an `INSERT` of literals |
| 15 | LSP root anchor `[".git"]` compiled into the FE | `app/src/modules/lsp/lib/sessionManager.ts:80` — `const markers = preset.rootMarkers.length > 0 ? preset.rootMarkers : [".git"]` | an EMPTY declared marker list is silently replaced by a compiled anchor on the GDD-IDE path, so the operator cannot declare "no markers". The Rust-side twin of this is ruled by cascade 24: an ABSENT list is an incomplete declaration that reports and refuses, and an explicitly EMPTY one anchors at the repo root. **This FE site is UNOWNED — no droplet, no cascade** |

### Isolation — what is NOT yet true (do not cite §1's isolation bullet as evidence)

- **Zero parent inheritance is NOT established.** The adapter routes generated settings/MCP + a
  RunDir cwd, but `--settings` loads ADDITIONAL settings, so omitted keys still inherit. Unproven
  until the isolation canary is green.
- **A RunDir is NOT filesystem confinement.** `..` and absolute paths escape it, and the claude and
  codex adapters accept an arbitrary declared cwd through `resolve_cwd`. Real confinement needs the
  settings sandbox (`denyRead`/`denyWrite`, OS-enforced, currently unused).
- **Context minimality does NOT hold on omp** (`adapters/omp.rs:52-58`): omp's denied tools STAY
  ADVERTISED to the model and fail closed at the approval gate. On that adapter the denylist buys
  authority-gating-by-refusal and buys NOTHING for context. Only the claude adapter actually removes
  tools from the advertised set.
- **Lagom's cross-harness settings/instruction TRANSLATION half is NOT BUILT.** Only the authority
  gating half (narrow-only merge) ships. `HYLLA.md` §1 states the dual-purpose requirement as
  normative; nothing implements translation, and **no unit for it exists in
  `docs/MVP_EXECUTION_PLAN.md`** — the older claim that it "is a named unit" was false.
- **Every settings.db-sourced profile has an EMPTY env.** `PROFILE_COLUMNS` omits the column and
  `row_to_profile` synthesizes `env: BTreeMap::new()` (`hylla-settings/src/harness.rs:398`). That is
  intended for secret safety, but it also means api-key spawns cannot resolve their key
  (`MissingApiKeyValue` (`hylla-harness/src/adapters/mod.rs:177`)). **FORK-3 is CLOSED by DL-206 — do
  not re-ask it.** The empty `env` is CORRECT and stays; the key NAME is what persists, and the VALUE
  resolves at spawn time via `hylla-runtime`'s `run::with_resolved_api_key`. What remains is the
  ASSEMBLY gap (DL-283), tracked in the group-2 row above — not a ruling.
- **LAGOM GATING ITSELF IS SOUND — do not plan against it as if it were.** Three legs, all shipped:
  real removal from `tools/list` (`visible_router_tools`, `crates/hylla-mcp/src/lib.rs:667`), a
  per-call refusal (`self.scope().check_tool(...)` at `:701`, inside the hand-written `call_tool`),
  and pinned authority args stripped from the agent-visible schema and re-injected on every call
  (`crates/hylla-harness/src/gate.rs:358-370`), with fail-loud pin drift. **OPEN, awaiting a developer
  ruling:** `packaging/lagom/researcher.toml:53` grants read-only `hylla_concept_group` to subagents.

### Search, embeddings, enrichment — measured state

- **`search` has no caller `limit`; it DOES carry a cursor.** `SearchQuery`
  (`hylla-model/src/search_types.rs:44-74`) has no `limit` field, but `after: Option<Cursor>` sits
  at `:73`. It is capped at `DEFAULT_SEARCH_LIMIT = 20` (`hylla-storage-libsql/src/search.rs:110`),
  and truncation IS reported, so NO-SILENT-CAPS holds.
  **UNVERIFIED — route as an UNKNOWN, do not assert either way: whether the adapter actually honors
  `after` to page past hit 20.**
- **`Storage` ships 19 mutating methods.** Any claim of "three entrypoints, one write unit" is
  false; see `HYLLA.md` §1's two-band write contract for which are general and which are narrow.
- **FIVE production `with_content_embedding` sites, TWO distinct methods.**
  `IngestPipeline::with_content_embedding` (`hylla-ingest/src/pipeline.rs:524`) is called from
  `hylla-cli/src/cmd/ingest.rs:276`, `hylla-ingest/src/code_only.rs:91` and
  `hylla-mcp/src/tools/ingest.rs:641`. `LiveFeApi::with_content_embedding`
  (`hylla-fe-api/src/api.rs:362`) is called from `hylla-fe-api/src/bin/devserver.rs:510` and
  `app/src-tauri/src/hylla.rs:331`. A one-site grep expectation reads as unsatisfied and proves
  nothing.
- **An undeclared ingest is REJECTED before any node write, on every ingest surface.**
  `IngestError::MissingEmbeddingDeclaration` (`hylla-ingest/src/pipeline.rs:278`) is raised in
  `ingest_inner` at `:1125-1130`, after the ChangeSet is built and before storage; all five public
  entrypoints funnel there (`:552`, `:579`, `:612`, `:643`, `:679`). CLI ingest resolves `None` and
  defers to that guard (`hylla-cli/src/cmd/ingest.rs:266-270`). FE / Tauri / devserver reach it
  through `code_only_pipeline` (`hylla-fe-api/src/api.rs:531-556`). MCP cannot express the omission:
  `HyllaServer.content_embedding` is a non-`Option` `ContentEmbeddingRuntime` field
  (`hylla-mcp/src/lib.rs:333`) and a required ctor parameter (`:476`). Executed proof:
  `cargo nextest run -p hylla-ingest -E 'test(vectorless_eligible)'` → 3 passed, incl.
  `vectorless_eligible_content_is_rejected_with_zero_nodes_published` (`pipeline.rs:2637`), which
  asserts exact `eligible_nodes == 2` and zero committed rows.
- **The vector-less receipt IS on the success DTOs.** FE: `IngestSummary.embedded`
  (`hylla-fe-api/src/dto.rs:370`), three-state, `None` = no configured pass. MCP:
  `IngestOutput.content_embedded` (`hylla-mcp/src/tools/ingest.rs:522`), set from
  `IngestReport::embedding.embedded()` (`:576`). FE additionally branches typed:
  `FeError::MissingEmbeddingDeclaration` (`dto.rs:105`) and `UnresolvableContentEmbedding`
  (`dto.rs:143`, mint sealed to `ingest_start`, `api.rs:534-536`).
- **OPEN FORK, not a blocker and not resolved — the reject is not universal across `hylla-cli`, and
  whether it must become so is the question awaiting a ruling in the D2.5 block.** The evidence here
  argues DL-161 does not require it. `resolve_embed_content_dim` (`hylla-cli/src/cmd/common.rs:214`) returns `Ok(None)` on
  absence (`:225`) and logs a diagnostic (`:223`). That tolerance is DELIBERATE and load-bearing:
  refusing there would reject the contentless ingest DL-161 permits and move enforcement off the
  eligible-content oracle at `pipeline.rs:1126-1128`. `serve` rejects locally in `build_server`
  (`cmd/serve.rs:141-143`, `ContentRuntimeError::CorpusWidthUnresolved`) because a long-lived server
  must hold a runtime for FUTURE ingests before it can know their content. `skill`
  (`cmd/skill.rs:196`) and `retraction` (`cmd/retraction.rs:298`) reach the corpus through
  `common::open_storage` (`common.rs:356-361`), which is NOT a bypass — it calls
  `open_corpus_with_cascade` (`:340`) which calls the same resolver (`:345`). `skill` is read-only
  over `GraphSource` and publishes nothing; `retraction` mints only contentless nodes. The
  unratified universal-reject claim is recorded as an open fork above.
- **ALL THREE crash-recovery legs are MET.** Enrichment's was long recorded as owed on the strength
  of `rg -ni 'crash|restart|resume|recover' crates/hylla-enrich/` → ZERO. **That grep is true and
  proves nothing.** Completion is a PERSISTED NODE FIELD, not a side store: `submit.rs:176` writes it
  through `apply_enrichment_cas`, and `handlers/ready.rs:95` reads `node.enrichment.is_some()` back
  off the committed band with `EnrichState` rebuilt per call (`:84`), never cached. Executed proof:
  `ready::durable_completion_survives_restart` — real on-disk libsql, connection **dropped and
  reopened**, post-restart ready set is exactly the unsummarized node. A second durable store would
  duplicate the indexed `nodes.enrichment_status` column and create a rival source of truth.
  **The lesson generalizes: a keyword grep is an absence-of-vocabulary oracle, never a
  conformance oracle** — the third such correction in one session.

### Versioning — the measured temporal carve-outs

**`HYLLA.md` §1's versioning bullet points HERE.** Two carve-outs make real time-travel the DESIGN,
not shipped behaviour:
1. **Vector search is HEAD-only.** `top_k` (`hylla-storage/src/traits.rs:2352`) takes no temporal
   predicate. Vector time-travel is ABSENT, so `top_k` cannot verify a historical window at all.
2. **Deletion and re-chunk eviction are inert for every locator-less kind (DL-198, DL-208).** Full
   scope and evidence in §0-START's THE ORDER OF WORK block. **Any HEAD query over a corpus that has seen a
   delete or an edit is UNSOUND until both are fixed.**

### Generation path — DL-193 conformance

**`HYLLA.md` §1's summary-enforcement bullet points HERE.** DL-193 rules that ALL summary and
concept generation MUST run as spawned harness agents and that `ChatModel` MUST NOT be the
generation path. **That is the TARGET. Production violates it today:**
`crates/hylla-mcp/src/tools/concepts.rs:780-782` builds `OpenAiCompat` + `ChatAnalogyJudge` and
`crates/hylla-concept/src/analogy/verdict.rs:206` calls `self.chat.generate(&prompt)` — production
code, since that file's `#[cfg(test)]` boundary is at `:952`. Any sentence saying generation *runs*
through harness agents is FALSE today.

### Secrets — bounded residuals after D2-α

The fix is real and CI-locked (`crates/hylla-settings/tests/secret_on_disk.rs`, permanent, never
`#[ignore]`d). **The scope of the erase claim is narrower than "no secret ever touched this disk":**
`secure_delete=ON` zeroes pages freed AFTER the pragma is set, so pages already on the freelist from
pre-v10 `UPDATE`s are NOT reached by `DROP COLUMN`, and no `VACUUM` runs. Page-size variation, much
larger legacy DBs, and `secure_delete=FAST` are UNMEASURED. **Proven: the column is gone and the
probed value's pages were zeroed. NOT proven: that every byte any prior version wrote is
unrecoverable.**
**Method + control leg** (four scan points, the `secure_delete=OFF` control that stayed RED at all
four, the 100 KB overflow-page fixture, `journal_mode=delete`): `docs/cascades/d2-alpha.md:151-201`.
**Raw artifacts:** `docs/evidence/D2A_V10_DELETE_MODE.txt`, `docs/evidence/D2A_SECRET_BASELINE.txt`.
§3 comms rigor requires method + data for every published metric; these were orphaned until now.
**The marker row is user-writable.** `settings` permits any key/value, so `migration.v10.env_dropped`
may pre-exist with user-authored content, and a pre-existing STRING is byte-indistinguishable from a
harvested variable name, so the merge preserves it. Hylla does NOT guess whether a string "looks
like a secret" — that heuristic is exactly the compiled-in policy the first rule forbids.
**NAMED FOLLOW-UP, not done:** have `setting_set` REJECT writes to reserved `migration.*` keys.

## 5. ORDERED PATH TO A WORKING GDD LOOP

**Dogfooding does NOT require MVP feature-complete.** NOT DONE: 2, 5, 6, 7. Step 1 is DONE.

1. ~~**Expose LSP registration**~~ — **DONE.** `hylla lsp add/list/remove` ships and lifts
   `lsp_gate`; see §4 defect 1 for the call sites and the e2e lock. **Everything downstream is now
   testable on real Rust**, which the old wording listed as blocked.
2. **Add `hylla_gdd_read{node_id}`** returning region bytes + current `region_hash`, **PLUS an explicit
   whole-file read variant** — `code.File` nodes can lack a region locator, so a region-only tool is
   insufficient. Without this, "agents never use built-in file tools" is unimplementable and every edit
   is a blind rewrite. (Registry currently ships only `hylla_gdd_commit`, `hylla_gdd_abandon`,
   `hylla_gdd_resume`.)
3. **Add a parse floor** — reject an edit whose post-edit tree has ERROR nodes, so `ScopeLost` stops
   masking syntax errors. VERIFIED ABSENT — no ERROR-node parse floor exists.
4. **Mint new declarations in the fold**, or at minimum fail loud with the untracked count.
   VERIFIED ABSENT — the fold does not mint newly-introduced declarations.
5. **Non-destructive exit** for disk-landed/graph-rejected: a path-scoped `hylla_gdd_rederive`.
6. **Wire `rename_changeset` into `move_file`** — defined at `hylla-gdd/src/rename.rs:63`, exported at
   `lib.rs:29`, **zero callers outside its own crate**.
7. **`hylla_gdd_status`.**
8. **G12b** regenerates `packaging/lagom/gdd-editor.toml` from the live registry (the file exists; the
   regeneration unit does not). It is a DERIVED artifact that goes stale whenever units 2, 5, or 7
   register a tool — model it as a `confluence` blocked_by all three, plus a drift check.
9. Strengthen the concurrency lock (disk-hash-vs-graph `file_raw_hash` equality, not XOR).
   **[UNVERIFIED]** · 10. Reconcile GDD docs. **[UNVERIFIED]**

## 6. LIVE HAZARD

Always-true operational hazards live in **`HYLLA.md` §11**; only current state belongs here.

**Every Sol dispatch prompt must pin `CARGO_TARGET_DIR` to
a standing dir, or DL-167 recurs through the lens rather than through the orchestrator** — the
hardened recipe in `.claude/skills/cascade/SKILL.md` does this.

## 7. SIBLING REPO `lagom` — ACTIVE CASCADE, UNCOMMITTED WORK, DIFFERENT RULES

**`/Users/evanschultz/Developer/hylla/lagom/main` @ `5c7ac1a`. The developer OWNS lagom and asked for
this fix. It is NOT a Hylla worktree and Hylla's rules do NOT apply there.**

**READ FIRST, every time:** lagom's own `CLAUDE.md`, `CASCADE_METHODOLOGY.md` (584 lines), `SPEC.md`
§3/§13, `SECURITY.md`. Differences that bite:
- **NOBODY BUT THE DEVELOPER RUNS GIT THERE** — no commit/push/add/tag/publish by orchestrator or any
  dispatched role. `cargo`/`just` ARE permitted (working-tree mutation is not a git mutation).
- **Gate is `just ci`**, not `cargo xtask ci`. It does NOT cover `lagom-py`, `lagom-wasm`/`go/`
  (workspace-excluded) — those need `just py*`, `just wasm`, `just go-test`.
- Droplet budget: **≥3 symbols / >80 LOC / >3 files** ⇒ sub-plan.
- **ABSOLUTE-CLAIM RULE (HARD) binds DISPATCH LANGUAGE**: a brief must say *"state exactly what is
  enforced and cite the lock"*, NEVER *"document X as fail-closed"*.
- **NO DRIFT**: a behavior change in `lagom-core` must propagate to CLI, Python, Node/TS, Go/wasm. A
  capability in one binding and missing in another is a BUG, not a backlog item.

### THE DEFECT (measured by probe d1 against `5c7ac1a`, executed)
`lagom_core::Policy`/`ToolPolicy`/`Constraint` derived `Deserialize` with **no `deny_unknown_fields`**,
so a misspelled key was SILENTLY DROPPED and `#[serde(default)]` substituted a WIDER policy:

| input | was | consequence |
|---|---|---|
| `default-presence = "drop"` | `Ok`, `default_presence = Keep` | sealed sandbox became **passthrough** |
| `{"tools":{"s":{"arg":{…pin…}}}}` | `Ok`, `args: {}` | **pin VANISHED; agent regained the argument** |
| `{"range":{"min":1,"maximum":5}}` | `Ok`, `Range{min:Some(1.0),max:None}` | **half the bound vanished, looked valid** |

**Worst part is not a typo scenario:** `default-presence` (kebab) is CANONICAL on the `lagom.toml`
face while core expects `default_presence` (snake), and each face rejects the other's spelling — a
copy-paste hazard between `lagom.toml` and mint JSON. Highest exposure was
`lagom-proxy/src/lib.rs:104` `parse_dynamic_overlay` (the `from_value` is `:108`), **SPEC §8.1's per-agent scoping mechanism**.

### DONE — uncommitted in the working tree, `just ci` GREEN
`crates/lagom-core/src/policy.rs` — `deny_unknown_fields` on `Constraint` (`:60`), `ToolPolicy`
(`:105`), `Policy` (`:134`), each with a doc comment citing its named lock inline per the
ABSOLUTE-CLAIM RULE. `crates/lagom-proxy/src/lib.rs:274` `mint_typoed_dynamic_overlay_key_is_rejected_not_silently_widened` — the overlay lock, **0 production LOC**.
Every guard proven red-able by toggling it off and reproducing d1's payload verbatim.
Developer rulings captured: route embedders through `lagom_config::load()` (NO `alias` on core;
Hylla already does this via `79db4810`) · accept the 0.x hard-error break on py/node/Go · accept the
regenerated committed `go/internal/wasmbin/lagom.wasm`.

### RESIDUAL — must reach the docs, do NOT let it be lost
`deny_unknown_fields` guards struct FIELDS. A typo'd **tool name** or **argument name** is a
`BTreeMap` KEY and is structurally uncatchable by it — `{"tools":{"serch":…}}` deserializes `Ok`.
That class is caught by `lagom-core/src/validate.rs:48-52,61-66` as `ProxyError::Drift` at
spawn/serve **against a live upstream**, NOT at mint time. So: a misspelled POLICY-SCHEMA key now
fails loud at mint; a misspelled TOOL/ARG name still passes mint.

### REMAINING NODES
`d7` parity fixtures (`expect: "err"` cases; verify py/node parity runners rebuild from source
first) · `d8` `just wasm` + `just go-test` + `just go-parity` (blocks d7 — go-parity embeds the
COMMITTED blob and would grade new err-cases against a stale engine) · `d9` Python · `d10` Node/TS ·
`d12` docs (CHANGELOG/README/FEATURES — owes the residual above, and `lagom-proxy/src/lib.rs:102-103`'s
"never swallow" claim which d1 FALSIFIED and the guards have since made true) · `d11` closeout.
`d6` (mint-record strictness, `mint.rs` — 4 types, over budget) is ADJACENT and prunable.
