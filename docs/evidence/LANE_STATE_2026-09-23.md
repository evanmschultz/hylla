# Lane state at 2026-09-23 — what every open lane holds, and what it owes

> **Read this with `docs/evidence/MVP_OWED_MAP_2026-09-21.md` (the path) and
> `docs/evidence/RECOVERY_OWED_AND_QUESTIONS_2026-09-22.md` (the owed list + open questions).**
> Rulings of these two days: DL-360 to DL-364.
>
> **NOTHING BELOW IS COMMITTED.** Every lane is at `lanes/wt-<job>` on branch `work/<job>`, zero
> commits ahead of main, holding uncommitted edits. A lane with uncommitted work is refused by the
> sweep, so the work is safe where it sits. Re-derive file counts with
> `git -C ../lanes/wt-<job> status --porcelain` before acting — this file rots.

**Main at the time of writing:** `e755b2c0`, quiet tree, local gate `GATE_RESULT: PASS` (30 steps;
e2e and coverage named as skipped). 335 commits exist only on this machine; hosted CI last saw main
on 2026-09-19. The push is the next thing, and it needs the pre-push hook (clean checkout + the Linux
jobs in Docker), which `prepushfix` fixed.

**Why the lanes stopped:** a weekly usage limit, hit 2026-09-22 ~10:00 UTC. Most lanes died between
their builder and their reviewer, so their work is UNREVIEWED. Treat every one as a draft.

## The dogfood path (resume these first)

| lane | holds | owes |
| --- | --- | --- |
| `phone-reconnect` | phone-side link client, MobileApp, rpc client, fakes (10 tracked, 7 new) | reviewer; the real simulator run |
| `phone-resize` | pty mod, remote rpc + rpc/pty, share.rs, mobile gridFit (17) | reviewer; the ownership-switch screenshots (DL-361 item 1) |
| `phone-settings` | desktop_settings, hylla.rs, lib.rs, pty session, CONTRIBUTING, SECURITY (18 + 6 new) | reviewer; the live on/off + refusal screenshots (DL-361 items 2-5) |
| `rv-phonelink` | net.rs, remote server/terminal/testing, frames (11) | reviewer; R15/R16/R17 fixes proven |
| `h1` | claude/codex/omp adapters, defaults, settings snapshot (10) | reviewer; the real spawn probe (DL-360 item 1) |
| `harness-route` | runtime lib, cli workflow, devserver, tauri hylla.rs, card_run (17) | reviewer; seeded enrichment route on a fresh data dir |
| `lagomproof` | Cargo.toml + lock + cli manifest (lagom-proxy dev-dep added) | the projection proof tests themselves (DL-360 item 7) |
| `prompts` | mcp prompt_profile/registry/lib, tauri settings_cmds, cli test (11) | reviewer; profile persisted and used by enrichment |
| `i3a` | ingest embedding/content_runtime/lib, bench bin, devserver, tauri (8) | reviewer; `_N` split proven on a production path |
| `dogfood-ingest` | ingest lsp calls/implements/imports/symbols, pipeline (5) | reviewer; the self-ingest run itself |
| `enrich-container` | enrich context/submit, mcp enrich (3) | reviewer; the grounding probe |
| `ka` | work model + fe-api card_answer/dto/lib, kanban FE tests (11) | reviewer round 3 (rounds 1-2 ran) |
| `kc` | lagom README + orchestrator policy, cli cmd, .mcp.json.example (5) | reviewer; the stdio proof |
| `m1` | mcp lib.rs server identity (1) | reviewer; the stdio `initialize` assertion |
| `fegreen` | biome.json, ui + ai-elements components, app src (36) | reviewer; a fully green e2e run twice |
| `rv-gddedits` | gdd coordinator/lib, mcp gdd (3) | reviewer; the dangling-WAL test |

## Owned packages (bage)

| lane | holds | owes |
| --- | --- | --- |
| `bage/lane-lspstatus` | `src/lsp.rs`, `tests/lsp_session.rs` | reviewer; then tag + release, then Hylla bumps |
| `bage/lane-walrevert` | `SPEC.md`, `src/session.rs`, `src/wal.rs` | reviewer; crash-point tests; same release |

## Parked 2026-09-22 (developer-approved cut from 42 lanes to the dogfood path)

`audit-denyjson` · `c1` · `carryover-vec` (holds only its red proving test; the fix needs `i3a`'s
`report.rs` — orchestrator ruled: re-embed carried summaries during ingest) · `cdproj` ·
`ci-hardening` (10 tracked incl. workflows, rust-toolchain, act.rs) · `docfix` (10, incl. HYLLA/SPEC/
CONTRIBUTING/KNOWN_RED) · `g0` (GDD copy-model plan, 4 rounds, reviewer still had findings) ·
`ickptm` (edges span CHECK) · `lanetools` · `leftovers` · `llm-dims` (13) · `notoml` (the TOML-removal
plan for DL-361 item 2) · `pdfium-binding` · `rv-appnames` (31) · `rv-ffe` · `s1` · `s4a` (mapeq crate
per DL-309) · `sqlite-plan` (empty — the DL-363 plan lane, never ran) · `storage-small` · `uaudit` ·
`w1` · `w2` · `wf-engine` · `probes` (empty) · `portharden` (parked earlier; the cargo-guard redesign
awaits DL-364's per-lane config approach) · `landrace` (land.py race fix, reviewed clean, held because
the developer questioned whether land.py should exist at all).

**Carried forward into `storage-small`, which already owns the file:** `crates/hylla-settings/src/migrate.rs`
mints its uuid default with `abs(random()) % 4`, which raises an integer-overflow error on `i64::MIN`
and so fails an insert at random. `hylla-audit` uses `random() & 3` for exactly this reason.

## Rulings from 2026-09-22/23 that change how the parked work resumes

- **DL-360** — spawned agent defaults (NONE by default), settings.db components + pointers, concept
  mapping per artifact then corpus, never-zero edge weight (RM42), real models never in CI, code first
  with docs never forgotten, the lagom + tmp-dir papers.
- **DL-361** — terminal ownership switches by interacting IN the terminal; settings.db only, TOML
  removed; empty phone command list = no shell; 0.0.0.0 refused; link toggle is live.
- **DL-362** — the phone and child apps keep their own settings; the connected host wins for core
  logic; a child gets only its declared settings.
- **DL-363** — stock SQLite only, complete before MVP. Not started. `hylla-deps` owns the bundled-
  SQLite version tripwire and stays off storage crates and `Cargo.lock`.
- **DL-364** — model and effort per agent; read-only agents on Sonnet unless they must dig; premise
  check first; two review rounds; no log pasting; no home-grown orchestration framework.

## Open questions still owed to the developer

The full list is section B of `docs/evidence/RECOVERY_OWED_AND_QUESTIONS_2026-09-22.md`. Still open
after 2026-09-22: graphify per lane and whether `land.py` survives (Q1); EPUB scope (Q10); the
container-embedding rule in ENRICHMENT mode (Q12); the GDD copy creation method (Q15); the non-agent
workflow step (Q17); dependency batch incl. the six exempt pins and Dependabot (Q22); branch
protection (Q23); the real-LLM concept proof tier (Q5); the scheduled concept pass owner (Q6).
