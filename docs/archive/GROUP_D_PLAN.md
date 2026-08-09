> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# GROUP D PLAN — GDD critical path → G12 dogfood proof (byte-verified 2026-07-18, main=961c1f2)

> **SUPERSEDED 2026-08-05. RETAINED, NOT DELETED.** The current GDD-to-dogfood ordering is
> `docs/HANDOFF.md` §5 ("ordered path to dogfooding"). **Do not delete:**
> referenced by `crates/hylla-mcp/src/tools/gdd.rs` and `docs/MVP_DECISIONS_LOG.md`.

> Two fable planners, ~205k tokens, all file:line byte-verified. **GDD_GAP_INVENTORY.md (~35%,
> 2026-07-12) is STALE** — Track V advanced its whole L0. This deck supersedes it for Group D.
> ORCH: ratify the unknowns (§Forks) before dispatching each gated unit, log a DL, then run the
> wave recipe (HANDOFF §3b). RISKY units = opus build / fable falsification + sol lens + probe
> harness.

## Byte-verified CURRENT STATE (main 961c1f2)

**LANDED (Track V + prior):** G1 whole-file legs (gdd.rs run_create/delete/move_file:425/516/600
+ tests) · G2 session/WAL (config-resolved wal_dir; Coordinator::recover coordinator.rs:150;
recover_gdd serve.rs:82; residue: HyllaServer::new temp_dir+uuid = test-only path lib.rs:199) ·
G3 intersection reingest (reingest.rs:396) · G5 CAS (traits.rs CasExpectation:304/WorkingAdvance:330/
advance_working_set:997; loud CAS gdd.rs:317; V2b-F1 resurrect guard gdd.rs:457) · trust gate
(gdd.rs trust_gate:801, call sites :341,:433,:524,:611-612, symlink-canonicalize test :3040) ·
V3a promote_working (promote.rs:59, traits.rs:1083) · mapping table (mapping.rs:48,98) · V7 ingest
reconcile + dirty-tree guard (pipeline.rs:125-135,276-281; reconcile.rs:57) · G14-A/B/D
(authority.rs version_pin:23/version_range:83/SpawnAuthority:182; authority_gate.rs read side).

**UNBUILT:** §3.8 shadow_id (0 hits) · 4 mode-2 ghosts + hylla_shadow_delete planned:true
(registry.rs:282,290,298,306,322) · hylla_gdd_commit (0 registry hits) · G14-C write authority (0
SpawnAuthority hits in tools/gdd.rs) · git worktree (0 hits in hylla-gdd/src, no session.rs) ·
LSP consultation (0 in GDD paths; no lsp table in settings.db migrate.rs:41-111) · §1.1.29
default-deny (claude adapters/claude.rs:64-67 has NO permissions.deny → default profiles VIOLATE
§1.1.29 today) · AF7/WG1/AF8 (DEFERRED.md:136,143,167). shadow.rs = admitted branch-copy
workaround (module doc :10-21, rebranch_id:70).

## DECK A — storage/session core (D1–D8)

| id | goal (abbrev) | risk | blocked_by |
|---|---|---|---|
| **D1** storage-hardening (AF7+WG1) | evict per-row close + forward-guard + incident-edge windows + working-band-edge reject + double evict staging + VeracityWrite TOCTOU (h) + atomic meta advance (i); AF7 f/g = document-only | risky | — |
| **D2** AF8 id↔scope coherence | NodeCore::validate id-prefix↔scope, typed reject at apply | risky | D1 (apply.rs overlap) |
| **D3** G7 mode-2 metadata legs | route 4 graph_edit ghosts as WORKING-BAND graph-only writes, flip planned:false; **GATE unknown #1** | risky | — |
| **D4** G14-C write contract | SpawnAuthority on ALL Wg/WgS write legs + registry conformance sweep (fix-the-class) | risky | D3 |
| **D5** G13 hylla_gdd_commit tool | MCP commit surface: gix commit THROUGH Hylla → ordinal → record_snapshot_version → promote_working, one atomic apply; ReconcileReport loud | risky | D4, D1 |
| **D6** G8 shadow over working-band | reimplement shadow surface (copy/diff/merge/delete) over working band; route hylla_shadow_delete; retire rebranch_id copy | risky | D3, D5 |
| **D7** G9a session workspace | git worktree on session branch + working-band scope; edits target worktree+working rows, live untouched until promote | risky | D5, D6, D1 |
| **D8** G9b abandon + crash recovery | session abandon (zero worktrees/rows) + kill-9 mid-session converge, incomplete-intent-only re-emit | risky | D7 |

Parallelism: **L0 = D1 ∥ D3** (disjoint crates); D2 after D1; then D4→D5→D6→D7→D8 serial
(gdd.rs/registry.rs shared seam). Orch dep: hylla-gdd needs gix (workspace-present via
hylla-ingest git.rs — orch adds).

## DECK B — proof/enforcement/LSP (L*, B*, CR*, G12*, SD1)

| id | goal (abbrev) | risk | blocked_by |
|---|---|---|---|
| **L1** LSP registry | settings.db lsp_servers table + typed API, BYO-only, no defaults (mirrors trusted_paths) | routine | — |
| **L2** GDD LSP gate | DL-40 refusal half: every write leg after trust_gate → lsp_gate; missing-LSP/missing-grammar = typed refuse, zero mutation; fail-closed | risky | L1 |
| **B1** bage LSP pool | (../bage) persistent server lifecycle keyed (root,language); rename/diagnostics migrate onto pool | risky | — |
| **B2** bage LSP requests | (../bage) hover/goto-def/find-refs on Client w/ still-indexing discipline | routine | B1 |
| **B3** hylla pool adopt | L2 probe + coordinator use pooled clients; **orch bage pin bump** | routine | B1, L2 |
| **CR1** graph-divergence recover | startup: working-row file_raw_hash vs disk mismatch → typed DivergenceReport + converge | risky | L2 |
| **CR2** session stale-seq | session journal + restart StaleSession + resume/abandon | risky | EXT:G9, EXT:G13, CR1 |
| **CR3** crash-matrix lock | kill-9 matrix at phase boundaries; promote all-or-nothing; partials never survive | risky | CR1, CR2, EXT:G13 |
| **G12a** default-deny profiles | §1.1.29: claude/codex/omp adapters deny builtin Read/Edit/Write + raw-git/shell-write; default-profile unit test | routine | — |
| **G12b** gdd-editor projection | regenerate packaging/lagom/gdd-editor.toml to final tool surface + pinned branch/snapshot args; parity test | risky | EXT:G7, EXT:G13, EXT:G14 |
| **G12c** dogfood e2e | **THE PROOF**: env-gated live — deny-profile agent completes read→edit→commit via GDD MCP + hylla_gdd_commit ALONE; hash-ledger + audit.db stream prove zero builtin mutation | risky | G12a, G12b, L2, EXT:G9, EXT:G13, CR2 |
| **G12d** xtask e2e target | cargo xtask e2e running env-gated suites, loud SKIP | routine | G12c |
| **SD1** spec-deltas | ORCH-AUTHORED: §1.1.3 mode-3 timing, SPEC.md:1649 BOM order → contract verbatim, §1.1.12 BYO-LSP | routine | — (orch) |

Parallelism: **L0 = L1 ∥ B1 ∥ G12a ∥ SD1**; L2 after L1; B2 after B1; CR1 after L2 ∥ B3; G12b/CR2
gated on EXTERNAL (Deck A) G7/G9/G13/G14; G12c penultimate; G12d + CR3 close.

## FORKS — orch must ratify before the gated unit (log a DL)

1. **G6 reconcile (before D3, LOAD-BEARING):** §3.8 shadow_id COW column VS working-band
   subsumption. **Planner REC = SUBSUME** — working band ALREADY is the COW overlay; shadow_id =
   a 3rd isolation mechanism w/ zero storage support; branch-full-copy violates
   never-artifact-copy-per-branch. Cost: one concurrent GDD session per (artifact,branch) —
   acceptable (lagom pins one branch/spawn); N-concurrent-shadows reopens the fork.
2. Shadow wire-name fate (D6): keep hylla_shadow_* names over working band (REC) vs retire.
3. **G13 commit mechanics:** DL-17 "receive-hash, no gix-commit" CONTRADICTS HYLLA.md "git commit
   THROUGH Hylla" + G12 dogfood (agent denied raw git can't mint the hash). **REC: Hylla creates
   the commit via gix on the trusted worktree**; receive-hash survives as orch/consumer convenience
   only, never the agent path.
4. D7 G9a size (L) — orch may re-split worktree plumbing vs MCP leg routing.
5. AF7 f/g (content_fingerprint 2nd anchor, per-batch anchors) ride D1 as doc-only, revisit post-G9.
6. G12a Bash-denial breadth: deny ALL Bash (REC — shell-write vectors bypass file denies) vs
   git+write patterns only.
7. LSP registry home: settings.db lsp_servers (REC — FE-editable) vs hylla-config TOML; FE-preset
   ↔ backend sync seam = separate FE unit?
8. L2 refusal matrix: code grammars = grammar+LSP; config = grammar only; docs = exempt (REC).
9. G12c audit mechanism: hash-ledger (REC, zero deps) vs notify fs-watch (new dep).
10. G12c fixture language: rust (REC, SKIP if no rust-analyzer) vs config-grammar (weaker proof).
11. codex/omp builtin-deny mechanism (unknown #7): needs a sonnet-floor research dispatch before
    G12a builds those two adapters (claude permissions.deny path verified).
12. CR2 wire surface: new MCP tools (REC, auditable) vs args on existing vs auto-resume.
13. B1/B2 bage release: version/tag + PR consent per bage lane.

## Bage-side (../bage, we own; PR #38 flow) = B1/B2 + AF15 residuals
persistent LSP lifecycle + hover/goto-def/find-refs (B1/B2); Lang::for_path Text fallback
parser.rs:18-19 = the DL-40 grammar-refusal must NOT ride this fallback. AF15 XH residual precision
(TS §8d.1 scope binding, macro-export facts, Python export folding) = separate roadmap.
