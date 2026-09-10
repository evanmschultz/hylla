# Premise audit — cascade 09-2026-08-25-toolgate

Author: premise-audit. Date: 2026-09-10. Root: /Users/evanschultz/Developer/hylla/hylla/main.

Examined 75 nonterminal node records: 61 directly in the cascade and 14 under superseded/. Reached all 75; 0 unreadable or unexamined. There are two duplicate ID spellings across those directories, so archived rows use a path-qualified label. Skipped premise judgments on the 80 complete/failed records. Verdicts: 16 KEEP, 52 ESCALATE, 7 STALE. Counts are audit coverage, not gates.

Read snapshot: 915e8d93fcd9ccf6ffb54110bda516103bf246b0. Other work advanced HEAD to 7ecacdd62f68cef8fa939adafc6b3f659e3c4b52 during the audit; git diff between those commits showed no changes to the audited hook, its suite, this cascade, or the ratification/constitution/spec/methodology files. Existing unrelated worktree changes were left alone. Code existence and behaviour judgments below are static byte/history judgments, not executed bypass claims.

Authority checked in the requested order: MVP_DECISIONS_LOG by DL number, HYLLA.md execution rules subject to ratified intent, SPEC normative detail, CASCADE_METHODOLOGY process, HANDOFF §0-START current-state warnings. No docs/archive material was used as current authority. The graphify query was a navigation aid only (21,305 graph nodes, 308 matches, output truncated to an approximately 1,000-token budget); all decisive claims were re-derived from source and git. No graph rebuild, QA dispatch, checker sweep, cargo, listening socket, or exploit execution was performed. Historical node comments and builder reports are attributed claims, never ratification.

Requested ruling cross-check: DL-193/DL-300 remove the chat generation/transport premise; none of these live acceptances requests a chat transport. DL-311/DL-312 require open event/board/taxonomy registries; none requests a compiled variant in those product registries. DL-196/DL-197 do apply to declaration ownership, and DL-275 explicitly names this gate's compiled policy constants. Finite shell grammar tokens are distinguished from persona/root policy, not automatically treated as product enums. DL-241/DL-242/DL-316 make measurements telemetry and block only on substance; no node was escalated for a count, sizing field or missing anchor. TG-C2 and predecessor TG-C1 carry unconditional checker-green requirements. DL-250's ingest trust-machine prohibition does not prohibit this development-harness gate; no ingest trust machinery is requested. DL-305 prohibits a prose dependency ledger; none is requested. DL-258 makes non-code development first class; this dev-tooling cascade adds no code-only product restriction.

Current routing for any later work: DL-317 keeps astra planning/plan falsification with the required different-family pairing; DL-318 makes Sol the builder at risk-scaled effort. Per HYLLA.md §5 and the audit brief, a Sol-built droplet takes Opus build falsification; Opus-built work takes Sol. DL-291 keeps persona QA read-only, allowed to run existing instruments and label unexecuted discrimination SUSPECTED. This audit assigns no models and performs no deferred QA. A KEEP on a QA node means its independent review remains wanted and unperformed in the node record; it is not a KEEP for rebuilding its already-shipped target, or a claim that the target will pass.

## Verdict table

| Node record | Verdict | One-line reason |
|---|---|---|
| superseded/TG-B1 | STALE | e9f7877c: this predecessor's mechanism/reachability work already shipped. |
| superseded/TG-B1-build-qa-falsification | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-B1-build-qa-proof | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-B1a | STALE | b11098f9/772aed53: mechanism arm and descriptor classification already shipped. |
| superseded/TG-B1a-build-qa-falsification | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-B1a-build-qa-proof | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-B1b | STALE | e9f7877c: this predecessor's mechanism/reachability work already shipped. |
| superseded/TG-B1b-build-qa-falsification | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-B1b-build-qa-proof | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-B3 | STALE | 63e3948d: pinned suite exemptions already shipped. |
| superseded/TG-build-qa-falsification | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-build-qa-proof | ESCALATE | DL-213/DL-288: pending predecessor review lacks a settled current purpose. |
| superseded/TG-C1 | ESCALATE | DL-316/DL-288: predecessor closeout requires checker-green and obsolete parity. |
| superseded/TG-P1 | ESCALATE | 63e3948d; DL-213: QA can run the suite now; any distinct probe obligation needs a ruling. |
| TG | ESCALATE | DL-238/DL-288: parser-only scope omits the OS rollout and conflicts with the best-effort ruling. |
| TG-build-qa-falsification | ESCALATE | DL-238/DL-288: root QA inherits the unresolved OS/declaration/parser scope. |
| TG-build-qa-proof | ESCALATE | DL-238/DL-288: root QA inherits the unresolved OS/declaration/parser scope. |
| TG-C2 | ESCALATE | DL-316/DL-288: checker-green and obsolete residual/parity clauses cannot govern closeout. |
| TG-EXPAND-P | STALE | 02077788: re-evaluating parameter-expansion detection already shipped. |
| TG-F2-build-qa-falsification-r2 | ESCALATE | DL-238: interpreter-ban QA would freeze a direction explicitly superseded. |
| TG-F3-build-qa-falsification-r2 | KEEP | DL-213: independent falsification of TG-F3's shipped guard is still owed. |
| TG-F3-build-qa-proof-r2 | KEEP | DL-213: independent proof of TG-F3's shipped guard is still owed. |
| TG-F5-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F5's shipped guard is still owed. |
| TG-F6-build-qa-falsification | ESCALATE | DL-238/DL-288: 'regardless of indirection' exceeds realpath/suffix record protection. |
| TG-F8 | ESCALATE | DL-211/DL-238: no DL found requiring the proposed empty/whitespace-path refusal. |
| TG-F8-build-qa-falsification | ESCALATE | TG-F8 scope unresolved (DL-211/DL-238); inherited contract cannot be silently chosen. |
| TG-F8-build-qa-proof | ESCALATE | TG-F8 scope unresolved (DL-211/DL-238); inherited contract cannot be silently chosen. |
| TG-F9 | ESCALATE | DL-211/DL-238: dash-destination scope and its conflicting flag guard need a ruling. |
| TG-F9-build-qa-falsification | ESCALATE | TG-F9 scope unresolved (DL-211/DL-238); inherited contract cannot be silently chosen. |
| TG-F9-build-qa-proof | ESCALATE | TG-F9 scope unresolved (DL-211/DL-238); inherited contract cannot be silently chosen. |
| TG-F11-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F11's shipped guard is still owed. |
| TG-F13-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F13's shipped guard is still owed. |
| TG-F14-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F14's shipped guard is still owed. |
| TG-F16-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F16's shipped guard is still owed. |
| TG-F17-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F17's shipped guard is still owed. |
| TG-F18-build-qa-falsification | ESCALATE | DL-238/DL-288: option-write QA claims every allowlisted tool; bytes model a subset. |
| TG-F18-build-qa-proof-r2 | ESCALATE | DL-238/DL-288: option-write QA claims every allowlisted tool; bytes model a subset. |
| TG-F19-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F19's shipped guard is still owed. |
| TG-F20-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F20's shipped guard is still owed. |
| TG-F21-build-qa-falsification | ESCALATE | DL-238 versus 68f6d512: existence/realpath QA conflicts with exact-string pinning. |
| TG-F22-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F22's shipped guard is still owed. |
| TG-F23-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F23's shipped guard is still owed. |
| TG-F23-build-qa-proof | KEEP | DL-213: independent proof of TG-F23's shipped guard is still owed. |
| TG-F24-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F24's shipped guard is still owed. |
| TG-F24-build-qa-proof | KEEP | DL-213: independent proof of TG-F24's shipped guard is still owed. |
| TG-F25-build-qa-falsification | KEEP | DL-213: independent falsification of TG-F25's shipped guard is still owed. |
| TG-F27 | ESCALATE | DL-288/DL-238: total child-process gating versus an admitted dev-time residual is a human fork. |
| TG-F27-build-qa-falsification | ESCALATE | TG-F27 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F27-build-qa-proof | ESCALATE | TG-F27 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F28 | ESCALATE | DL-288: executable git-config closure exceeds the established best-effort scope. |
| TG-F28-build-qa-falsification | ESCALATE | TG-F28 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F28-build-qa-proof | ESCALATE | TG-F28 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F29 | ESCALATE | DL-238/DL-288: all-tool write-option confinement is larger than the ratified parser scope. |
| TG-F29-build-qa-falsification | ESCALATE | TG-F29 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F29-build-qa-proof | ESCALATE | TG-F29 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F30 | STALE | 4542c694: per-run isolation of all three shared fixtures already shipped. |
| TG-F30-build-qa-proof | ESCALATE | DL-241/DL-242: shipped isolation still needs QA with a nonvacuous crash/count oracle. |
| TG-F31 | ESCALATE | DL-288: closing every unknown launcher is an unresolved authority-boundary expansion. |
| TG-F31-build-qa-falsification | ESCALATE | TG-F31 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F31-build-qa-proof | ESCALATE | TG-F31 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F32 | ESCALATE | DL-288/DL-197: universal name-independent write denial conflicts with the admitted parser limit. |
| TG-F32-build-qa-falsification | ESCALATE | TG-F32 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F32-build-qa-proof | ESCALATE | TG-F32 scope unresolved (DL-238/DL-288); inherited contract cannot be silently chosen. |
| TG-F33 | ESCALATE | DL-288: full real-shell fidelity is not an authorized replacement for the best-effort hook. |
| TG-F34 | ESCALATE | DL-238/DL-288: record integrity is wanted, but the hard-link/rename guarantee needs a bounded mechanism. |
| TG-F35 | ESCALATE | 9e41c2b8/DL-288: leading-redirection handling partly shipped; residual scope is unresolved. |
| TG-F36 | ESCALATE | DL-238/DL-288: choose the exemption's cwd contract before adding another pin rule. |
| TG-F37 | ESCALATE | DL-288: decide whether this surviving separator asymmetry should be repaired now. |
| TG-M1-build-qa-falsification-r2 | ESCALATE | DL-213/DL-288: review the shipped mechanism without restoring an obsolete no-caller baseline. |
| TG-M1a-build-qa-falsification-r2 | ESCALATE | DL-213/DL-288: review the shipped mechanism without restoring an obsolete no-caller baseline. |
| TG-M1a-build-qa-proof-r2 | ESCALATE | DL-213/DL-288: review the shipped mechanism without restoring an obsolete no-caller baseline. |
| TG-M2 | STALE | e9f7877c: unconfined mechanism-arm wiring already shipped. |
| TG-M2-build-qa-falsification | ESCALATE | DL-213/DL-318: review is owed, but its main-only/Edit-Write-only contract is obsolete. |
| TG-M2-build-qa-proof | ESCALATE | DL-213/DL-318: review is owed, but its main-only/Edit-Write-only contract is obsolete. |
| TG-P2 | ESCALATE | DL-288; bef7eb28/e93efce5: the probe requires obsolete residuals to remain open. |

## Escalations for the orchestrator and developer, in priority order

### 1. Resolve the dev-time boundary and declaration ownership

Nodes: `TG`, `TG-build-qa-proof`, `TG-build-qa-falsification`, `TG-F2-build-qa-falsification-r2`, `TG-M1-build-qa-falsification-r2`, `TG-M1a-build-qa-proof-r2`, `TG-M1a-build-qa-falsification-r2`.

DL-238 explicitly selects an OS boundary and agent-frontmatter hooks; DL-288 explicitly makes this parser best effort. Decide the remaining toolgate scope and whether the interpreter-ban review is transitional evidence or unwanted policy. DL-196/DL-197, reinforced for this exact gate by DL-275, leave compiled persona/root policy unresolved. The root cannot ratify itself, and shipped constants cannot supply the missing declaration authority.

### 2. Choose bounded hardening, OS enforcement, or an admitted residual

Nodes: `TG-F27`, `TG-F27-build-qa-proof`, `TG-F27-build-qa-falsification`, `TG-F28`, `TG-F28-build-qa-proof`, `TG-F28-build-qa-falsification`, `TG-F29`, `TG-F29-build-qa-proof`, `TG-F29-build-qa-falsification`, `TG-F31`, `TG-F31-build-qa-proof`, `TG-F31-build-qa-falsification`, `TG-F32`, `TG-F32-build-qa-proof`, `TG-F32-build-qa-falsification`, `TG-F33`, `TG-F18-build-qa-proof-r2`, `TG-F18-build-qa-falsification`.

These demand closure over arbitrary child programs, executable config, every tool's write options, unknown launchers, unlisted interpreters, or every real-shell construct while preserving benign use. No DL found authorizing that universal replacement for the best-effort hook. DL-238/DL-288 provide the governing direction but do not choose these specific policies. Separately reconcile TG-F27's reported real push with DL-288's retained-audit account; this audit did not validate either event claim from raw streams.

### 3. Set the record and exemption integrity contract

Nodes: `TG-F34`, `TG-F36`, `TG-F6-build-qa-falsification`, `TG-F21-build-qa-falsification`.

DL-238 retains node authorship and pinned-script hardening. Decide the intended hard-link/rename coverage, wrapper-cwd rule, and whether exact-string pinning (68f6d512) replaces the realpath/existence contract explicitly preserved by DL-238. These are real mechanism/authority forks, not missing field values. No destructive probe or planted executable was made.

### 4. Decide whether two bounded grammar repairs still warrant immediate work

Nodes: `TG-F35`, `TG-F37`.

The escaped-ampersand state/raw-text asymmetry survives. Leading-redirection handling, however, already shipped for the recognized forms in 9e41c2b8; its remaining syntax breadth is unresolved. DL-288 queues a closely related grammar exhibit instead of authorizing endless parser closure. Decide bounded residual work versus exhibits, without rebuilding the shipped command-position skip. No required execution pair was run in this comment-only audit.

### 5. Recut current QA/probe/closeout obligations around current behaviour

Nodes: `TG-P2`, `TG-C2`, `TG-M2-build-qa-proof`, `TG-M2-build-qa-falsification`, `TG-F30-build-qa-proof`.

TG-P2 requires already-repaired residuals to remain open; TG-C2 repeats them and requires unconditional checker-green, contrary to DL-316's substance rule. TG-M2 QA is still owed under DL-213 but assumes main-only wiring and an Edit/Write-only remedy that no longer matches recursive wiring or DL-318. TG-F30's core isolation already shipped; decide the remaining QA oracle, requiring completed runs rather than accepting absent counts after crashes. Restoring old behaviour to green these clauses is not authorized.

### 6. Decide whether the remaining operand-policy droplets have a real wanted purpose

Nodes: `TG-F8`, `TG-F8-build-qa-proof`, `TG-F8-build-qa-falsification`, `TG-F9`, `TG-F9-build-qa-proof`, `TG-F9-build-qa-falsification`.

No DL found specifically ratifying an empty/whitespace filename prohibition or the asserted dash-destination semantics. DL-211 confinement alone does not prove these proposed tests exercise a real escape. cp's LAST extraction does not inspect its empty source; dash-leading options need installed-command semantics and a coherent flag/operand distinction. Decide the real observable and scope before asking for implementation.

### 7. Resolve the retained nonterminal predecessor obligations

Nodes: `superseded/TG-B1-build-qa-falsification`, `superseded/TG-B1-build-qa-proof`, `superseded/TG-B1a-build-qa-falsification`, `superseded/TG-B1a-build-qa-proof`, `superseded/TG-B1b-build-qa-falsification`, `superseded/TG-B1b-build-qa-proof`, `superseded/TG-build-qa-falsification`, `superseded/TG-build-qa-proof`, `superseded/TG-C1`, `superseded/TG-P1`.

These ten records are not terminal under the supplied status rule, even though they sit under superseded/. Two root-QA IDs collide with active IDs. No DL found ratifying a separate current dispatch on the predecessor contracts. Decide whether each is historical evidence or an independently owed review; the auditor will not retire it. Suite exemptions and later carrier fixes also make several inherited 'QA cannot run' and 'MUST still allow' clauses false.

Additional authorization/history reconciliation: TG-EXPAND-P is STALE as a build because 02077788 shipped it. DL-288 had explicitly queued that sibling as a dogfood exhibit, and HYLLA.md §6 still says it is queued rather than patched. The later implementation commit proves code presence, not a new developer ruling; this historical discrepancy is reported without converting it into fresh build work.

## Per-node answers

The same shared audit is attached as a comment to each live record; use that record's path-qualified section below. These are findings only, never status transitions, outcomes, acceptance edits or repair authorization.

### superseded/TG-B1 — STALE

1. Premise: DL-211/DL-238 support confinement with DL-288's best-effort limit. The missing mechanism/caller premise is now gone.
2. Already moot in code: _confined(root):1388, write_segment_verdict():1453, _redirections():1297, main():2490-2505 and command_verdict():2376-2382 provide the mechanism and caller. Commits b11098f9, 772aed53, 160518c6 and e9f7877c shipped the pieces.
3. Acceptance coherence: Its legacy baseline and descriptor clauses are internally inconsistent or refer to removed detectors. Those do not justify reconstructing work already in the tree. This verdict does not retire the record or certify any QA.

### superseded/TG-B1-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority.

### superseded/TG-B1-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. The clause that QA cannot run the suite is byte-false after 63e3948d, and evidence is pinned to the unresolved TG-P1 predecessor.

### superseded/TG-B1a — STALE

1. Premise: DL-211/DL-238 support confinement with DL-288's best-effort limit. The missing mechanism/caller premise is now gone.
2. Already moot in code: _confined(root):1388, write_segment_verdict():1453, _redirections():1297, main():2490-2505 and command_verdict():2376-2382 provide the mechanism and caller. Commits b11098f9, 772aed53, 160518c6 and e9f7877c shipped the pieces.
3. Acceptance coherence: Its legacy baseline and descriptor clauses are internally inconsistent or refer to removed detectors. Those do not justify reconstructing work already in the tree. This verdict does not retire the record or certify any QA.

### superseded/TG-B1a-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. It requires inline repo writes and dynamic-target residuals to remain allowed even though e93efce5/e9f7877c now inspect them; restoring a bypass to satisfy that is not authorized.

### superseded/TG-B1a-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. The clause that QA cannot run the suite is byte-false after 63e3948d, and evidence is pinned to the unresolved TG-P1 predecessor.

### superseded/TG-B1b — STALE

1. Premise: DL-211/DL-238 support confinement with DL-288's best-effort limit. The missing mechanism/caller premise is now gone.
2. Already moot in code: _confined(root):1388, write_segment_verdict():1453, _redirections():1297, main():2490-2505 and command_verdict():2376-2382 provide the mechanism and caller. Commits b11098f9, 772aed53, 160518c6 and e9f7877c shipped the pieces.
3. Acceptance coherence: Its legacy baseline and descriptor clauses are internally inconsistent or refer to removed detectors. Those do not justify reconstructing work already in the tree. This verdict does not retire the record or certify any QA.

### superseded/TG-B1b-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. It requires inline repo writes and dynamic-target residuals to remain allowed even though e93efce5/e9f7877c now inspect them; restoring a bypass to satisfy that is not authorized.

### superseded/TG-B1b-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. The clause that QA cannot run the suite is byte-false after 63e3948d, and evidence is pinned to the unresolved TG-P1 predecessor.

### superseded/TG-B3 — STALE

1. Premise: The record's sole purpose is enabling pinned suites for QA; DL-213 supports review access and DL-238 later broadens the OS-confinement direction.
2. Already moot in code: EXEMPT_SUITES and EXEMPT_SCRIPTS at subagent_gate.py:1180-1186 include all three named suites. git log -S EXEMPT_SUITES identifies 63e3948d28ac7e41e081063cf715fee695bad7d1 (2026-08-26).
3. Acceptance coherence: Acceptance is empty but the purpose is independently provably shipped. Do not recreate an exemption or repair this historical predecessor during the audit.

### superseded/TG-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority.

### superseded/TG-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority.

### superseded/TG-C1 — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. Its unconditional checker-green and pre-change confined parity requirements conflict with substance-only review and the changed bytes.

### superseded/TG-P1 — ESCALATE

1. Premise: DL-213 supports independent reviews, not automatically duplicate reviews of abandoned contracts. No DL found granting this retained predecessor a separate present-day purpose. A superseded-directory name alone is not retirement under this audit's status rule.
2. Already moot in code: This nonterminal file is still on disk. The sanctioned loader uses d/id.json and does not recurse (node.py:212-217); two archived root-QA IDs also exist in the active directory. Current mechanism wiring shipped in e9f7877c, suite access in 63e3948d, and quote/clobber handling in bef7eb28 plus later carrier recursion.
3. Acceptance coherence: Human must decide whether this is historical evidence to retain or a genuinely owed distinct dispatch, and which current target/contract it would assess. Neither the directory move nor the old cascade's self-description supplies authority. Its stated reason for existing (QA cannot run this suite) died in 63e3948d. The remaining measurements may overlap TG-P2; that does not establish the whole independent probe was performed.

### TG — ESCALATE

1. Premise: DL-211 ratifies planner/QA confinement. DL-238 expressly folds OS confinement and agent-frontmatter hooks into toolgate; DL-288 makes this command-string hook best effort. DL-196/DL-197 forbid unoverrideable policy; DL-275 explicitly applies that defect to the gate's persona/root constants. No DL found ratifying this root's exact enumerated command policy as the whole intended scope.
2. Already moot in code: subagent_gate.py:695-767 still defines persona/root/command policy in Python; main():2490-2505 already wires mechanism checking. _redirect_target was replaced by _redirections (92d8e66e), and INPLACE_EDIT by command-aware scanning (160518c6).
3. Acceptance coherence: Acceptance freezes obsolete detectors and an unchanged confined baseline while demanding changed descriptor behaviour. It omits DL-238's rollout and prescribes only Edit/Write although DL-318 requires apply_patch for Codex builders. Human must choose the remaining dev-time scope and declaration ownership.

### TG-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211 ratifies planner/QA confinement. DL-238 expressly folds OS confinement and agent-frontmatter hooks into toolgate; DL-288 makes this command-string hook best effort. DL-196/DL-197 forbid unoverrideable policy; DL-275 explicitly applies that defect to the gate's persona/root constants. No DL found ratifying this root's exact enumerated command policy as the whole intended scope.
2. Already moot in code: subagent_gate.py:695-767 still defines persona/root/command policy in Python; main():2490-2505 already wires mechanism checking. _redirect_target was replaced by _redirections (92d8e66e), and INPLACE_EDIT by command-aware scanning (160518c6). This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. Acceptance freezes obsolete detectors and an unchanged confined baseline while demanding changed descriptor behaviour. It omits DL-238's rollout and prescribes only Edit/Write although DL-318 requires apply_patch for Codex builders. Human must choose the remaining dev-time scope and declaration ownership.

### TG-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211 ratifies planner/QA confinement. DL-238 expressly folds OS confinement and agent-frontmatter hooks into toolgate; DL-288 makes this command-string hook best effort. DL-196/DL-197 forbid unoverrideable policy; DL-275 explicitly applies that defect to the gate's persona/root constants. No DL found ratifying this root's exact enumerated command policy as the whole intended scope.
2. Already moot in code: subagent_gate.py:695-767 still defines persona/root/command policy in Python; main():2490-2505 already wires mechanism checking. _redirect_target was replaced by _redirections (92d8e66e), and INPLACE_EDIT by command-aware scanning (160518c6). This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. Acceptance freezes obsolete detectors and an unchanged confined baseline while demanding changed descriptor behaviour. It omits DL-238's rollout and prescribes only Edit/Write although DL-318 requires apply_patch for Codex builders. Human must choose the remaining dev-time scope and declaration ownership.

### TG-C2 — ESCALATE

1. Premise: Closeout and honest limits are wanted under DL-211/DL-288; DL-241/DL-242/DL-316 reject arithmetic/record-shape vetoes.
2. Already moot in code: Current split_segments, carrier recursion and mechanism wiring invalidate the named separator/process residuals and old confined baseline. No closeout outcome exists in this live record.
3. Acceptance coherence: 'check_nodes ... is GREEN' is an unconditional closeout requirement without a substance distinction. The root scope is itself unresolved and the handoff residual list would restate fixed defects. Human must define a substance-based closeout against the chosen current scope.

### TG-EXPAND-P — STALE

1. Premise: DL-288 explicitly queued the parameter-expansion sibling as a dogfood exhibit; it did not authorize treating the hook as a total boundary. Independently of dispatch timing, its build premise is now moot.
2. Already moot in code: git log -S '_reevaluating_param_ops' identifies 02077788deb84db0eb62cd14de2db83f6e9416c6 (2026-09-08). subagent_gate.py:2247-2334 defines the operator set, scanner, refusal and production reader; test.py:1963-2008 covers executing and inert forms.
3. Acceptance coherence: The acceptance's core detector and controls exist. This is not independent certification of the builder's execution report or authority to mark complete. The post-DL-288 dispatch provenance remains an orchestrator question.

### TG-F2-build-qa-falsification-r2 — ESCALATE

1. Premise: DL-238 explicitly supersedes DL-216's interpreter ban and orders probe-first OS confinement; DL-291 keeps QA read-only, not necessarily interpreter-banned.
2. Already moot in code: CONFINED_TOOLS at :767 and _write_command_verdict():1552 still refuse unlisted interpreters; b39cc071 built that rule. Bytes establish the old posture remains, not that it remains the desired end state.
3. Acceptance coherence: Human must decide whether this lens is evidence on an interim guard or obsolete policy enforcement. It must not ratify a permanent interpreter ban merely because it matches current code.

### TG-F3-build-qa-falsification-r2 — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Review of positional path confinement remains wanted under DL-211; the ordinary-flag controls are coherent. No new hardcoded policy or production generation path is requested.
2. Already moot in code: Target implementation is present (020c7b40): _confined():1388-1417 and dash-redirection controls at test.py:594-620. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F3-build-qa-proof-r2 — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Review of positional path confinement remains wanted under DL-211; the ordinary-flag controls are coherent. No new hardcoded policy or production generation path is requested.
2. Already moot in code: Target implementation is present (020c7b40): _confined():1388-1417 and dash-redirection controls at test.py:594-620. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F5-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Review of the named compound-command cases is coherent as a bounded regression check under DL-213/DL-288, not a claim to recognize every future shell grammar.
2. Already moot in code: Target implementation is present (581d85a0): command_word_indices():1886-1947 and compound-command test rows. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F6-build-qa-falsification — ESCALATE

1. Premise: DL-238 preserves node-writer authorship, while DL-288 bars an unqualified hook-boundary claim.
2. Already moot in code: _reaches_json():1373-1385 follows symlink realpaths and case-folds suffixes (5296ace4), but contains no hard-link identity check; TG-F34 carries the related live design question.
3. Acceptance coherence: The QA's universal indirection clause exceeds the specific symlink/case tests. Human must choose the record-integrity mechanism or narrow this review's promise; a passing pair of examples cannot choose it.

### TG-F8 — ESCALATE

1. Premise: DL-211 wants real confinement; DL-238 moves the authority boundary to the OS. No DL addresses rejecting empty or whitespace-only argument paths as a standalone feature.
2. Already moot in code: _confined():1407-1409 returns True for stripped-empty input. _write_command_verdict():1610-1612 selects the last operand for cp, so the record's cp '' x example does not exercise the empty SOURCE as a write target.
3. Acceptance coherence: The purported fail-open has no demonstrated out-of-root effect, the nominated example does not localize to the empty-target branch, and stripping whitespace conflates an empty string with a possible filename. Human must rule whether any work is wanted and what real write-target oracle supports it.

### TG-F8-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211 wants real confinement; DL-238 moves the authority boundary to the OS. No DL addresses rejecting empty or whitespace-only argument paths as a standalone feature.
2. Already moot in code: _confined():1407-1409 returns True for stripped-empty input. _write_command_verdict():1610-1612 selects the last operand for cp, so the record's cp '' x example does not exercise the empty SOURCE as a write target. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The purported fail-open has no demonstrated out-of-root effect, the nominated example does not localize to the empty-target branch, and stripping whitespace conflates an empty string with a possible filename. Human must rule whether any work is wanted and what real write-target oracle supports it.

### TG-F8-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211 wants real confinement; DL-238 moves the authority boundary to the OS. No DL addresses rejecting empty or whitespace-only argument paths as a standalone feature.
2. Already moot in code: _confined():1407-1409 returns True for stripped-empty input. _write_command_verdict():1610-1612 selects the last operand for cp, so the record's cp '' x example does not exercise the empty SOURCE as a write target. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The purported fail-open has no demonstrated out-of-root effect, the nominated example does not localize to the empty-target branch, and stripping whitespace conflates an empty string with a possible filename. Human must rule whether any work is wanted and what real write-target oracle supports it.

### TG-F9 — ESCALATE

1. Premise: Confinement is ratified by DL-211, with the OS direction in DL-238. No DL found ratifying this specific dash-token policy or the claimed dash-tree write effect.
2. Already moot in code: _write_command_verdict():1610 retains the dash-token filter before LAST/ALL selection; _confined():1388 no longer treats dashness as a flag. The source pattern remains, but this audit did not execute a file-mutating destination experiment.
3. Acceptance coherence: The heading says UNCONFINED while the witness uses a confined persona; the guard preserves flag dropping while the objective needs command-aware operand semantics. A permitted string alone does not prove the installed command writes that destination. Human must settle the wanted operand contract, not merely flip fixture verdicts.

### TG-F9-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. Confinement is ratified by DL-211, with the OS direction in DL-238. No DL found ratifying this specific dash-token policy or the claimed dash-tree write effect.
2. Already moot in code: _write_command_verdict():1610 retains the dash-token filter before LAST/ALL selection; _confined():1388 no longer treats dashness as a flag. The source pattern remains, but this audit did not execute a file-mutating destination experiment. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The heading says UNCONFINED while the witness uses a confined persona; the guard preserves flag dropping while the objective needs command-aware operand semantics. A permitted string alone does not prove the installed command writes that destination. Human must settle the wanted operand contract, not merely flip fixture verdicts.

### TG-F9-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. Confinement is ratified by DL-211, with the OS direction in DL-238. No DL found ratifying this specific dash-token policy or the claimed dash-tree write effect.
2. Already moot in code: _write_command_verdict():1610 retains the dash-token filter before LAST/ALL selection; _confined():1388 no longer treats dashness as a flag. The source pattern remains, but this audit did not execute a file-mutating destination experiment. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The heading says UNCONFINED while the witness uses a confined persona; the guard preserves flag dropping while the objective needs command-aware operand semantics. A permitted string alone does not prove the installed command writes that destination. Human must settle the wanted operand contract, not merely flip fixture verdicts.

### TG-F11-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Review of grouping preservation remains meaningful under DL-213/DL-288; it does not require reimplementing the shipped tokenizer.
2. Already moot in code: Target implementation is present (02fa46b5): _word_break():1821, command_word_indices():1886 and grouped git controls. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F13-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. DL-238 explicitly keeps pinned-script hardening. Reviewing the environment-assignment rule and sanctioned-script controls remains coherent; no variable-name denylist is required.
2. Already moot in code: Target implementation is present (b1711e19): _write_command_verdict():1587-1600 refuses environment assignments before exempt scripts. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F14-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. The named process-substitution/body-control obligation is bounded and coherent under DL-213/DL-288.
2. Already moot in code: Target implementation is present (4afcd576): _mask_substitutions():406-410 extracts process-substitution bodies; command_verdict():2340-2352 recurses. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F16-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Review of modelled wrapper option/value parsing and the explicit xargs refusal remains meaningful; these are tests of shipped recognized forms, not proof of a complete launcher boundary.
2. Already moot in code: Target implementation is present (265c2fa2): _skip_wrapper():1739, WRAPPER_GRAMMARS():1685 and REFUSED_WRAPPERS():1715. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F17-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Checking that an opaque substitution is not erased in an authority-bearing position remains a valid independent review. Executable git-config scope is separately escalated on TG-F28.
2. Already moot in code: Target implementation is present (614563c1): SUBST at :352, _mask_substitutions():361 and _git_command_verdict():2144-2154. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F18-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports QA and DL-211 supports confinement, but DL-238 orders OS enforcement and DL-288 disclaims total command-string confinement.
2. Already moot in code: 30bd281a introduced _argv_write_targets():1120; VALUE_WRITE_OPTS():886 only covers sort plus operand/sed handling. git/tree remain allowed without the general option surface the acceptance quantifies over.
3. Acceptance coherence: Human must choose the intended covered grammar or OS scope. The lens currently grades a broader contract than the shipped narrow extractor; TG-F29 explicitly owns the unresolved extension.

### TG-F18-build-qa-proof-r2 — ESCALATE

1. Premise: DL-213 supports QA and DL-211 supports confinement, but DL-238 orders OS enforcement and DL-288 disclaims total command-string confinement.
2. Already moot in code: 30bd281a introduced _argv_write_targets():1120; VALUE_WRITE_OPTS():886 only covers sort plus operand/sed handling. git/tree remain allowed without the general option surface the acceptance quantifies over.
3. Acceptance coherence: Human must choose the intended covered grammar or OS scope. The lens currently grades a broader contract than the shipped narrow extractor; TG-F29 explicitly owns the unresolved extension.

### TG-F19-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. DL-213 supports the outstanding review; DL-288 permits testing the declared limited guard without asserting universal subprocess containment. This QA does not add policy constants.
2. Already moot in code: Target implementation is present (c9b88eb7): _gh_api_verdict():2016 and _gh_verdict():2052 consult the read-only topic/verb policy. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F20-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. The caller-reachability check is coherent and has a localized observable; later code shipping does not perform this pending independent falsification.
2. Already moot in code: Target implementation is present (02fa46b5): main():2495-2505 sends every nonempty subagent command to command_verdict without a raw-git prefilter. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F21-build-qa-falsification — ESCALATE

1. Premise: DL-238 expressly preserves DL-216 realpath-equality hardening; DL-288 does not explicitly select its replacement. DL-213 still wants independent review.
2. Already moot in code: _is_validator_run():1226-1288 now explicitly compares strings without resolving the operand or checking file existence. 68f6d512 shipped this new mechanism. The acceptance still requires existence and resolution.
3. Acceptance coherence: Human must decide whether the retained DL-238 mechanism or the later string-only design is intended, then identify which contract the lens should grade. A later implementation commit is not itself a ratified reversal.

### TG-F22-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. Payload-versus-outer-word evaluation remains a coherent bounded review under DL-213/DL-288.
2. Already moot in code: Target implementation is present (24a73d64): _carrier_payloads():648-652 obtains eval bodies through _eval_payload and command_verdict():2390-2402 recurses. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F23-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. The oracle names tokenizer output for ANSI-C quoting, not an unrelated deny reason. DL-213 supports the still-pending review of that shipped bounded contract.
2. Already moot in code: Target implementation is present (02fa46b5): _ansi_c_body():236, _prerender():290-339 and split_tokens():1649. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F23-build-qa-proof — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. The oracle names tokenizer output for ANSI-C quoting, not an unrelated deny reason. DL-213 supports the still-pending review of that shipped bounded contract.
2. Already moot in code: Target implementation is present (02fa46b5): _ansi_c_body():236, _prerender():290-339 and split_tokens():1649. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F24-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. The unparseable-segment refusal is a concrete existing behaviour that can still be independently reviewed; no total parseability guarantee is required.
2. Already moot in code: Target implementation is present (e9f7877c): command_verdict():2358-2375 refuses unparseable segments on both mechanism and confined routes. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F24-build-qa-proof — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. The unparseable-segment refusal is a concrete existing behaviour that can still be independently reviewed; no total parseability guarantee is required.
2. Already moot in code: Target implementation is present (e9f7877c): command_verdict():2358-2375 refuses unparseable segments on both mechanism and confined routes. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F25-build-qa-falsification — KEEP

1. Premise: DL-213 ratifies independent proof and falsification after every dispatch. DL-291 permits read-only QA and running existing instruments; DL-317/DL-318 govern current model routing. DL-238 preserves interpreter/script anchoring; reviewing path-spelled planted-interpreter rejection remains coherent. The wrapper-cwd interaction is separately escalated on TG-F36.
2. Already moot in code: Target implementation is present (e329d5d3): _is_validator_run():1269-1288 requires a bare interpreter and exact pinned script spelling. This node is pending with no outcome. Source history proves the code exists, not that this independent lens completed; no completed equivalent review was established.
3. Acceptance coherence: Coherent as review of the cited, bounded observable. Old 'ALLOW today' statements and suite baselines are historical red-before claims, not current expectations. Any mutation remains builder/orchestrator evidence under DL-291; this premise audit did not run QA or certify its tests.

### TG-F27 — ESCALATE

1. Premise: DL-288 says this hook is a consumer-harness convenience and the audit/effect compare is the boundary. DL-238 already selects OS confinement for QA. No DL found ordering a new universal subprocess interceptor for unconfined builders.
2. Already moot in code: On the mechanism arm, _write_command_verdict():1538-1552 uses known in-place/write grammar and skips the confined tool allowlist. Arbitrary interpreter program contents are not inspected by _carrier_payloads():629-663.
3. Acceptance coherence: The node demands all hidden child commands be observed while preserving ordinary interpreter use, and cites a §6 guarantee DL-288 removed. It also alleges a real push; that claimed incident must be reconciled with DL-288's no-retained-mutation statement, not treated as audit-established here. Human must choose an OS boundary, an explicitly bounded improvement, or an exhibit.

### TG-F27-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-288 says this hook is a consumer-harness convenience and the audit/effect compare is the boundary. DL-238 already selects OS confinement for QA. No DL found ordering a new universal subprocess interceptor for unconfined builders.
2. Already moot in code: On the mechanism arm, _write_command_verdict():1538-1552 uses known in-place/write grammar and skips the confined tool allowlist. Arbitrary interpreter program contents are not inspected by _carrier_payloads():629-663. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The node demands all hidden child commands be observed while preserving ordinary interpreter use, and cites a §6 guarantee DL-288 removed. It also alleges a real push; that claimed incident must be reconciled with DL-288's no-retained-mutation statement, not treated as audit-established here. Human must choose an OS boundary, an explicitly bounded improvement, or an exhibit.

### TG-F27-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-288 says this hook is a consumer-harness convenience and the audit/effect compare is the boundary. DL-238 already selects OS confinement for QA. No DL found ordering a new universal subprocess interceptor for unconfined builders.
2. Already moot in code: On the mechanism arm, _write_command_verdict():1538-1552 uses known in-place/write grammar and skips the confined tool allowlist. Arbitrary interpreter program contents are not inspected by _carrier_payloads():629-663. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The node demands all hidden child commands be observed while preserving ordinary interpreter use, and cites a §6 guarantee DL-288 removed. It also alleges a real push; that claimed incident must be reconciled with DL-288's no-retained-mutation statement, not treated as audit-established here. Human must choose an OS boundary, an explicitly bounded improvement, or an exhibit.

### TG-F28 — ESCALATE

1. Premise: Orchestrator-only git remains required; DL-288 rejects a complete command-string authority claim. No DL found specifying which git-config values may be refused while harmless configuration must remain allowed.
2. Already moot in code: _git_command_verdict():2123-2158 skips -c values via GIT_FLAG_WITH_ARG and returns immediately on a read-only verb. The bytes still have the bypass shape; no pager command was executed during this audit.
3. Acceptance coherence: Acceptance requires classification of every executable value while the suggested blanket undecidable-value denial conflicts with its harmless -c ALLOW guard. Human must choose a bounded config contract or accept the audit-level residual before a builder implements policy.

### TG-F28-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. Orchestrator-only git remains required; DL-288 rejects a complete command-string authority claim. No DL found specifying which git-config values may be refused while harmless configuration must remain allowed.
2. Already moot in code: _git_command_verdict():2123-2158 skips -c values via GIT_FLAG_WITH_ARG and returns immediately on a read-only verb. The bytes still have the bypass shape; no pager command was executed during this audit. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. Acceptance requires classification of every executable value while the suggested blanket undecidable-value denial conflicts with its harmless -c ALLOW guard. Human must choose a bounded config contract or accept the audit-level residual before a builder implements policy.

### TG-F28-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. Orchestrator-only git remains required; DL-288 rejects a complete command-string authority claim. No DL found specifying which git-config values may be refused while harmless configuration must remain allowed.
2. Already moot in code: _git_command_verdict():2123-2158 skips -c values via GIT_FLAG_WITH_ARG and returns immediately on a read-only verb. The bytes still have the bypass shape; no pager command was executed during this audit. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. Acceptance requires classification of every executable value while the suggested blanket undecidable-value denial conflicts with its harmless -c ALLOW guard. Human must choose a bounded config contract or accept the audit-level residual before a builder implements policy.

### TG-F29 — ESCALATE

1. Premise: DL-211 wants confined writes; DL-238 chooses an OS boundary instead of making interpreter parsing authoritative. DL-288 confirms the hook's best-effort role.
2. Already moot in code: CONFINED_TOOLS includes tree/git; VALUE_WRITE_OPTS at :886 only maps sort. _argv_write_targets():1120-1153 handles declared option/operand tables and sed, with no generic unknown-tool refusal. git read verbs return before option inspection.
3. Acceptance coherence: The node asks every allowlisted tool's write surface to be sound while preserving ordinary reads; it also absorbs remeasurement of previously shipped tools. Human must decide whether the work is OS-rollout conformance, a bounded parser guard, or a new command-policy project.

### TG-F29-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211 wants confined writes; DL-238 chooses an OS boundary instead of making interpreter parsing authoritative. DL-288 confirms the hook's best-effort role.
2. Already moot in code: CONFINED_TOOLS includes tree/git; VALUE_WRITE_OPTS at :886 only maps sort. _argv_write_targets():1120-1153 handles declared option/operand tables and sed, with no generic unknown-tool refusal. git read verbs return before option inspection. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The node asks every allowlisted tool's write surface to be sound while preserving ordinary reads; it also absorbs remeasurement of previously shipped tools. Human must decide whether the work is OS-rollout conformance, a bounded parser guard, or a new command-policy project.

### TG-F29-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211 wants confined writes; DL-238 chooses an OS boundary instead of making interpreter parsing authoritative. DL-288 confirms the hook's best-effort role.
2. Already moot in code: CONFINED_TOOLS includes tree/git; VALUE_WRITE_OPTS at :886 only maps sort. _argv_write_targets():1120-1153 handles declared option/operand tables and sed, with no generic unknown-tool refusal. git read verbs return before option inspection. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The node asks every allowlisted tool's write surface to be sound while preserving ordinary reads; it also absorbs remeasurement of previously shipped tools. Human must decide whether the work is OS-rollout conformance, a bounded parser guard, or a new command-policy project.

### TG-F30 — STALE

1. Premise: DL-241/DL-242 support a trustworthy discriminating oracle. No DL specifically requests a pass-count target; the purpose is eliminating shared-fixture interference, not increasing counts.
2. Already moot in code: git log -S 'subagent_gate_fixtures_' identifies 4542c6949325f28eeef4560a40c46ef3977caca5 (2026-09-05). test.py:22-33,86-112,2065-2066 place link fixtures and the planted fixture under a unique FAKE_ROOT.
3. Acceptance coherence: The shared-path premise is gone. Acceptance's missing-count/crash ambiguity survives as QA work, and process-bearing fixture names still exist; neither justifies rebuilding fixture isolation. No concurrent suite was run in this audit.

### TG-F30-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-241/DL-242 support a trustworthy discriminating oracle. No DL specifically requests a pass-count target; the purpose is eliminating shared-fixture interference, not increasing counts.
2. Already moot in code: git log -S 'subagent_gate_fixtures_' identifies 4542c6949325f28eeef4560a40c46ef3977caca5 (2026-09-05). test.py:22-33,86-112,2065-2066 place link fixtures and the planted fixture under a unique FAKE_ROOT. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The matching-pass-count clause can pass vacuously if a run crashes without a count; the target's own comment identifies this and it remains in acceptance. Human must decide the corrected observable (N successful completed runs) and whether copied-root provenance suffices. No record field was repaired.

### TG-F31 — ESCALATE

1. Premise: Read-only git remains wanted, but DL-288 calls the hook best effort. No DL found ordering generic recognition of every argv/stdin launcher.
2. Already moot in code: WRAPPER_GRAMMARS():1685 and REFUSED_WRAPPERS():1715 remain finite; command_word_indices yields an unknown program as the command word, and _git_command_verdict returns None when it is not git/gh. The gap is not shown shipped closed.
3. Acceptance coherence: The acceptance covers any launcher yet requires benign uses to allow; unknown program semantics cannot be established by the current string parser. Human must choose explicit supported grammar, OS enforcement or an admitted residual.

### TG-F31-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. Read-only git remains wanted, but DL-288 calls the hook best effort. No DL found ordering generic recognition of every argv/stdin launcher.
2. Already moot in code: WRAPPER_GRAMMARS():1685 and REFUSED_WRAPPERS():1715 remain finite; command_word_indices yields an unknown program as the command word, and _git_command_verdict returns None when it is not git/gh. The gap is not shown shipped closed. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The acceptance covers any launcher yet requires benign uses to allow; unknown program semantics cannot be established by the current string parser. Human must choose explicit supported grammar, OS enforcement or an admitted residual.

### TG-F31-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. Read-only git remains wanted, but DL-288 calls the hook best effort. No DL found ordering generic recognition of every argv/stdin launcher.
2. Already moot in code: WRAPPER_GRAMMARS():1685 and REFUSED_WRAPPERS():1715 remain finite; command_word_indices yields an unknown program as the command word, and _git_command_verdict returns None when it is not git/gh. The gap is not shown shipped closed. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The acceptance covers any launcher yet requires benign uses to allow; unknown program semantics cannot be established by the current string parser. Human must choose explicit supported grammar, OS enforcement or an admitted residual.

### TG-F32 — ESCALATE

1. Premise: DL-197 forbids presenting deny-by-name as authority; DL-288 already resolves this hook's authority claim as best effort. DL-238 provides the OS direction. No DL found requiring arbitrary-command semantic classification here.
2. Already moot in code: _write_command_verdict():1538-1552 still uses name-keyed in-place scanning on mechanism mode. However main():2490-2505 now reaches that arm, shipped e9f7877c; the record's 'NO PRODUCTION CALLER' premise is obsolete.
3. Acceptance coherence: Remaining coverage is real but the proposed all-writing/all-non-writing distinction is broader than this parser can justify. Human must decide whether to narrow the guarantee, declare an executable policy, or implement a different boundary.

### TG-F32-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-197 forbids presenting deny-by-name as authority; DL-288 already resolves this hook's authority claim as best effort. DL-238 provides the OS direction. No DL found requiring arbitrary-command semantic classification here.
2. Already moot in code: _write_command_verdict():1538-1552 still uses name-keyed in-place scanning on mechanism mode. However main():2490-2505 now reaches that arm, shipped e9f7877c; the record's 'NO PRODUCTION CALLER' premise is obsolete. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. Remaining coverage is real but the proposed all-writing/all-non-writing distinction is broader than this parser can justify. Human must decide whether to narrow the guarantee, declare an executable policy, or implement a different boundary.

### TG-F32-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-197 forbids presenting deny-by-name as authority; DL-288 already resolves this hook's authority claim as best effort. DL-238 provides the OS direction. No DL found requiring arbitrary-command semantic classification here.
2. Already moot in code: _write_command_verdict():1538-1552 still uses name-keyed in-place scanning on mechanism mode. However main():2490-2505 now reaches that arm, shipped e9f7877c; the record's 'NO PRODUCTION CALLER' premise is obsolete. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. Remaining coverage is real but the proposed all-writing/all-non-writing distinction is broader than this parser can justify. Human must decide whether to narrow the guarantee, declare an executable policy, or implement a different boundary.

### TG-F33 — ESCALATE

1. Premise: DL-288 explicitly defers grammar bypass exhibits rather than claiming totality. No DL found selecting a mandatory executing shell or authorizing a universal multi-shell recognizer.
2. Already moot in code: _mask_substitutions():361-416 explicitly handles $(), backticks, >() and <(); the tool environment reports zsh. This does not by itself establish which shell every consumer harness runs or prove the exact =() outcome after later paren handling.
3. Acceptance coherence: The node spans shell/config discovery, grammar inventory, mechanism choice and total behavioural preservation. Human must choose supported shell scope and whether this is an exhibit or new hardening work; code reading cannot settle that product/process choice.

### TG-F34 — ESCALATE

1. Premise: DL-238 explicitly retains node-writer authorship as a hook duty; DL-211 supports confinement. DL-288 prevents describing the parser as a complete filesystem boundary.
2. Already moot in code: _reaches_json():1373 checks a realpath suffix, not inode aliases; MUTATING_CMDS uses LAST for ln/mv, and source checking at :1611 is mechanism-only. No hard-link or record-renaming mutation was run.
3. Acceptance coherence: The record offers either narrowing the guarantee or extending the mechanism, and this audit may choose neither. Human must decide the required record-integrity boundary and acceptable link/rename restrictions without promising all indirection is closed.

### TG-F35 — ESCALATE

1. Premise: Read-only git is still required, but DL-288 specifically makes grammar bypass work best effort and queues a related exhibit. No DL found specifically authorizing this new parser repair.
2. Already moot in code: git log -S 'span = _redirection_span(tokens, i)' identifies 9e41c2b8d9927f876020d654a54b321c2e65c923 (2026-09-05). command_word_indices calls _effective_cmd_index, which now skips recognized leading redirects at :1991-1997. _REDIR_OPS/:463 models several forms, but not the &>-prefixed token; no execution claim for that residual is made here.
3. Acceptance coherence: The original 'tracker skips only assignments and wrappers' premise is byte-false. Generic leading-redirection handling is already built, while the acceptance quantifies over all such syntax. Human must decide the wanted residual grammar under DL-288 instead of sending a builder to add the existing skip again. This is partial shipment, not proof that the whole universal contract is satisfied.

### TG-F36 — ESCALATE

1. Premise: DL-238 preserves pinned-script hardening while ordering OS confinement. DL-288 bars a total command-string boundary claim. No DL found choosing absolute-only scripts or the proposed wrapper-option denial.
2. Already moot in code: WRAPPER_GRAMMARS:1690-1693 consumes env -C/--chdir; _is_validator_run():1285-1288 checks REPO_CWD against REPO_ROOT without considering wrapper chdir. Exact-string pinning shipped in 68f6d512 but leaves this interaction.
3. Acceptance coherence: The property is wanted as record/tooling integrity, but 'no client input can move' is broader than this hook's observed inputs and the record offers two incompatible implementations with different legitimate-use costs. Human must select the bounded pin contract and rollout relation; no planted script was created.

### TG-F37 — ESCALATE

1. Premise: Read-only git remains required; DL-288 makes the hook best effort and defers a closely related grammar exhibit. No DL found specifically authorizing this escaped-separator repair.
2. Already moot in code: split_segments():156-166 resets prev_gt on escape, uses prev_gt for pipe, but uses cur.endswith(('>','<')) for ampersand. That exact state/raw-text asymmetry survives; the escaped-greater-than pipe control at test.py:432 covers its neighbour.
3. Acceptance coherence: A bounded state-based correction is plausible, but this audit has not established the required execution pair and cannot choose another parser build over the DL-288 exhibit policy. Human must confirm immediate scope or defer it explicitly.

### TG-M1-build-qa-falsification-r2 — ESCALATE

1. Premise: DL-213 wants independent QA; DL-196/DL-197 and DL-275 flag compiled gate policy, and DL-288 limits authority claims to best effort.
2. Already moot in code: _confined(root) and mechanism mode ship in b11098f9; command-aware in-place/source handling ships in 160518c6. main now calls this arm through e9f7877c. No independent outcome exists for this pending round.
3. Acceptance coherence: The stored contract assumes unchanged caller/baseline state or universally denies writes using only five examples. Human must choose historical delta verification versus current bounded behaviour and resolve policy ownership, rather than disable today's caller to satisfy the old baseline.

### TG-M1a-build-qa-falsification-r2 — ESCALATE

1. Premise: DL-213 wants independent QA; DL-196/DL-197 and DL-275 flag compiled gate policy, and DL-288 limits authority claims to best effort.
2. Already moot in code: _confined(root) and mechanism mode ship in b11098f9; command-aware in-place/source handling ships in 160518c6. main now calls this arm through e9f7877c. No independent outcome exists for this pending round.
3. Acceptance coherence: The stored contract assumes unchanged caller/baseline state or universally denies writes using only five examples. Human must choose historical delta verification versus current bounded behaviour and resolve policy ownership, rather than disable today's caller to satisfy the old baseline.

### TG-M1a-build-qa-proof-r2 — ESCALATE

1. Premise: DL-213 wants independent QA; DL-196/DL-197 and DL-275 flag compiled gate policy, and DL-288 limits authority claims to best effort.
2. Already moot in code: _confined(root) and mechanism mode ship in b11098f9; command-aware in-place/source handling ships in 160518c6. main now calls this arm through e9f7877c. No independent outcome exists for this pending round.
3. Acceptance coherence: The stored contract assumes unchanged caller/baseline state or universally denies writes using only five examples. Human must choose historical delta verification versus current bounded behaviour and resolve policy ownership, rather than disable today's caller to satisfy the old baseline.

### TG-M2 — STALE

1. Premise: DL-211/DL-238 support confinement/tool enforcement, subject to DL-288's best-effort limit. This node's reason to build is the missing call path.
2. Already moot in code: git log -S 'mechanism = agent_type not in WRITE_CONFINED_AGENTS' identifies e9f7877cb06d9b6d9ff9cb4f578cb3e813c77860 (2026-08-31). main():2490-2505 and command_verdict():2376-2382 execute that path; tests:776 and 1150 pin builder/closeout DENY.
3. Acceptance coherence: The work is shipped. Its main-only implementation constraint does not match the shipped recursive wiring, and Edit/Write-only remedy lags DL-318; those are for planner/QA reconciliation, not another wiring build.

### TG-M2-build-qa-falsification — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211/DL-238 support confinement/tool enforcement, subject to DL-288's best-effort limit. This node's reason to build is the missing call path.
2. Already moot in code: git log -S 'mechanism = agent_type not in WRITE_CONFINED_AGENTS' identifies e9f7877cb06d9b6d9ff9cb4f578cb3e813c77860 (2026-08-31). main():2490-2505 and command_verdict():2376-2382 execute that path; tests:776 and 1150 pin builder/closeout DENY. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The work is shipped. Its main-only implementation constraint does not match the shipped recursive wiring, and Edit/Write-only remedy lags DL-318; those are for planner/QA reconciliation, not another wiring build.

### TG-M2-build-qa-proof — ESCALATE

1. Premise: DL-213 supports independent QA in principle. DL-211/DL-238 support confinement/tool enforcement, subject to DL-288's best-effort limit. This node's reason to build is the missing call path.
2. Already moot in code: git log -S 'mechanism = agent_type not in WRITE_CONFINED_AGENTS' identifies e9f7877cb06d9b6d9ff9cb4f578cb3e813c77860 (2026-08-31). main():2490-2505 and command_verdict():2376-2382 execute that path; tests:776 and 1150 pin builder/closeout DENY. This pending QA node has no outcome; code shipping alone does not discharge it.
3. Acceptance coherence: The lens inherits its target's unresolved acceptance and must not grade a silently selected replacement. The work is shipped. Its main-only implementation constraint does not match the shipped recursive wiring, and Edit/Write-only remedy lags DL-318; those are for planner/QA reconciliation, not another wiring build.

### TG-P2 — ESCALATE

1. Premise: Honest residual measurement remains supported by DL-211's enforcement-claim rule and DL-288. No DL ratifies preserving a bypass merely to keep an old probe green.
2. Already moot in code: split_segments():122-177 is quote-aware and tracks the clobber operator; bef7eb28 shipped clobber handling. command_verdict recurses into inline shell payloads (e93efce5 and later commits), judges dynamic writes, and now reaches unconfined writes (e9f7877c).
3. Acceptance coherence: The probe explicitly expects inline repo writes and dynamic targets to ALLOW, and quoted separators and scratch clobber forms to DENY. Several required outcomes now contradict the bytes. Human must choose the residuals still worth measuring and replace inherited expected verdicts without restoring holes.

## Instruction provenance

ABSENT: no instruction in this audit session told this auditor to prefer shell reads and heredoc writes over dedicated tools. Historical reports describe earlier agents receiving and refusing such a directive; that is not a directive issued to this auditor. Reads used the user's permitted sed/head/rg route; the only evidence-file write used apply_patch, and all node writes use the absolute-path node.py comment verb with --body-file. No git mutation or change to node status, outcome, objective, acceptance, paths, ordering or other fields is authorized or performed by this audit.
