VERDICT: **REFUTED** · node `PG-C-plan-qa-proof-r2` (round 2, terminal) · 2 BLOCKING, 6 MAJOR, 5 MINOR
Nothing written: brief forbids `docs/` writes, so no outcome recorded — this text is the deliverable. Read-only throughout; no git mutation.

**BLOCKING**

B1 · PG-C1 clause 1 (`PG-C1:24`) is not constructible in its declared crate+paths. `crates/hylla-llm/Cargo.toml:11-20` has no `hylla-config`; dev-deps are `pretty_assertions` + `hylla-test-support` (whose deps are `hylla-model`+`hylla-storage` only). `rg -n PROMPT_TAXONOMY_DEFAULTS_TOML crates | rg -v hylla-config` → **zero hits**: the production key set is unreachable from `hylla-llm`. Paths = `render.rs` only, so DL-259's manifest carve-out does not apply (`Cargo.toml` not in `paths`). "For EVERY key the declared taxonomy names" therefore ENUMERATES a self-authored table while reading as RANGES — the dominant defect class. Kind side ranges fine (`PromptKind::all`, `mod.rs:308`); key side does not. Sol r1 MAJOR re-derived, UPHELD, upgraded (unrepairable inside `paths`).

B2 · PG-C3 clause 2 (`PG-C3:25`) names an observable that does not exist, and is false as worded. `ReadyUnit` carries `node_ids`+`level` only (`crates/hylla-enrich/src/ready.rs:59-69`); `AuthorizationReadySnapshot` publishes `candidates`+`node_cores` (`handlers/ready.rs:38-45`). The wait set is `Unit.dep_nodes` (`plan.rs:39`), obtainable only by re-running `EnrichmentPlan::from_graph` over a `deps` list the test itself builds — the "second table" the clause forbids — and `is_import_edge` is `pub(crate)` (`handlers/context.rs:133`), invisible from `hylla-mcp` where clause 2's primary command runs (`PG-C3:73`). Worse: `dep_nodes` is containment ∪ imports (`handlers/ready.rs:123`), so equality with an imports-only context set holds only because clause 2's fixture omits containment; clause 1's fixture (one containment child + one imports dep) makes it FALSE for a correct implementation. Neither r1 twin raised this.

**MAJOR**

M1 · PG-C2 cannot reach the operator-declared taxonomy layer as scoped. `resolve_node_type(raw, &Cascade, &BTreeMap<String,NodeType>)` (`crates/hylla-config/src/prompts.rs:230-234`); `HyllaServer` holds trust/audit/settings/weights/commit_identity/content_embedding — no `Cascade` (`crates/hylla-mcp/src/lib.rs:287-333`); `serve.rs:141` builds one and drops it. `paths` = `tools/enrich.rs` only → builtin-only resolution passes clauses 1 and 4, with no stated coverage limit. Sol r1 MAJOR **HOLDS at HEAD**.

M2 · PG-C2 clause 1 has no falsifier for wrong-but-declared kind. FALSIFIER 4 mutates content, FALSIFIER 3 covers undeclared kinds; resolving `code.Method`→`code.function` still fences the correct content and passes (`PG-C2:22,81`). Sol r1 MAJOR **HOLDS**.

M3 · **Group axis unfalsified across the whole drop.** Parent clause 2 says "per node type, action and group" (`PG-C:22`); no child clause discriminates group. `prompt_templates` keys on `(prompt_group,node_type,action)` at HEAD (`crates/hylla-settings/src/prompt.rs:22-36,48-78`), so a compiled-in group name passes every clause. NEW.

M4 · PG-C3 clause 3's dependency-NODE pin half has no mutation; FALSIFIER 3 mutates only the edge query (`PG-C3:26` vs `:77`). Sol r1 MAJOR **HOLDS**.

M5 · PG-C4 composes into none of PG-C's four acceptance clauses, and its subject has zero production reach: `rg -n EmbedInput crates` returns hits **only** in `hylla-llm/src/prompts/mod.rs`; `crates/hylla-concept/src/analogy/prefilter.rs:210-212` embeds raw `c.summary`, no template. Its clause 3 (re-scope the real universal at `hylla-llm/src/prompts/mod.rs:1011`) is genuine work — but DL-299 lane work, not "a stored template reaches a model path".

M6 · PG-C's own scope declaration understates the drop. `paths` = `hylla-enrich/src/handlers/context.rs` alone while children edit `render.rs`, `mod.rs`, `fence.rs`, `hylla-mcp/src/tools/enrich.rs`; `crates` omits `hylla-mcp`; `validation_plan` `-p hylla-llm -p hylla-enrich` never builds `hylla-mcp`, where two of four children land. Co-scheduling hazard against PG-D/PG-G.

**MINOR**

m1 · `PG-C4:43` "CONTROL (clause 4)" names a clause withdrawn by PG-C4's own comment (`:59`) — which itself calls a mutation-less CONTROL "the visible fingerprint of a clause that cannot fail". Residue.
m2 · `PG-C4` `sizing.prod_files: 1` vs three files in `paths`.
m3 · PG-C1's stated coverage limit ("ten code kinds and four paper levels") is stale: `prompts.rs:58-85` declares 12 `code.*`, 5 `doc.*`, 5 `book.*`; `PromptKind` gained `Book(BookLevel)` (`mod.rs:261`). Clause mechanism is drift-proof; the prose is not.
m4 · PG-C2's "if PG-A ships no default-group concept, report BLOCKED" is stale — `DEFAULT_PROFILE` ships (`crates/hylla-settings/src/lib.rs:53`).
m5 · PG-C2's residual calls the in-process-handler limit "bounded by U5 parity"; `registry.rs:536 tool_doc_parity` locks names/docs, not the new output field's wire shape. A tool-contract claim wants a stdio test (`crates/hylla-cli/tests/serve_audit_wired.rs`) or an honest restatement.

**Round-1 disagreement, resolved at bytes**
- r1 proof's 4 BLOCKING (all PG-C4) are genuinely CLOSED: `paths` now include `mod.rs`+`fence.rs` (`PG-C4:17-21`), clause 2 names the `shipped_body` macro (`mod.rs:344`), clause 3 re-scopes the real universal by PREDICATE with the cardinality pin (`mod.rs:1011`, pin at `:1004`), `risky: true`, three mutation-named falsifiers present. VERIFIED.
- Sol r1's PG-C4 BLOCKING is factually right at bytes but no longer matches PG-C4's current clauses; it survives as M5, not as stated.
- Sol r1 MINOR on `PG-C:9` CLOSED — objective now says the bodies already ship.
- Sol r1 MAJORs on C1/C2/C3 all re-derived and UPHELD (B1, M1, M2, M4).

**Anchors** · every `anchor_state: "existing"` symbol exists. Exact: `enrich.rs:538/283/486/578/590`, `mcp/lib.rs:310`, `context.rs:133/154/273/332/395`, `ready.rs:116`, `render.rs:47`, `MVP_DECISIONS_LOG.md:10542`. Drifted (symbol present, line moved): `hylla-llm/prompts/mod.rs:268→328`, `:315→400`, `:248→308`; `hylla-config/prompts.rs:36→58`, `:183→230`; `hylla-settings/prompt.rs:17→25`. No `"new"` anchors declared. Blockers exist: `PG-SEAL` complete, `PG-B4` complete, `PG-B7` pending (correctly gates PG-C1: `Template.body: &'static str` + `Copy` at `mod.rs:316-326` blocks a `String` stored body).

**Process** · graphify first (`graph_stats`: 20079 nodes / 51971 edges). No shell-I/O / `cat`-`sed`-heredoc system-reminder was received this session; had one arrived it would have been refused. Disclosure: one search was issued as `rg -rn` — `-r` consumed the next token as a replacement and produced garbage; discarded and re-run with `-n`, no claim rests on it. `cd` and `[` were refused by the persona gate; worked around with absolute paths.