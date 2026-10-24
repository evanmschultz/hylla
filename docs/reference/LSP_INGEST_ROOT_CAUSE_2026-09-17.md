# Why language-server ingest never landed (2026-09-17)

Read-only investigation, landed from its hand-back, with evidence checked against current files.

## Summary

Hylla had a working language-server ingest once: the Go-era gopls adapter. The Rust rewrite deleted
it on 2026-07-07, and the same day an ORCHESTRATOR ruling — not a developer ruling — deferred LSP past
MVP. Static resolution was then built, documented as a "real fallback tier" and marked COMPLETE. Since
then every LSP requirement has been worded as "LSP adds recall on top of a static graph that is
correct", never as "a graph built without LSP is incomplete, so ingest refuses". No test anywhere
fails when LSP is absent. Both LSP cascades died in plan-QA before any builder ran: 24 was capped and
closed, 52 is still circling. The 2026-09-10 handoff rewrite dropped LSP ingest entirely.

## 1. Code state

- Ingest invokes no language server: zero hits for `bage::lsp|LspPool|prepare_call_hierarchy|
  outgoing_calls|lsp_command` in crates, app/src-tauri/src and xtask. The only "lsp" in
  `crates/hylla-ingest/src` is a doc comment at `resolve/mod.rs:69`. Ingest emits no `calls` edges.
- `crates/hylla-ingest/src/resolve/mod.rs` is a pure static module-path resolver ("never shells
  out"), consumed by the imports and references passes (`builder/code.rs:1375, :1523, :2035`); three of
  four `SiteKind` arms are dead in production.
- `crates/hylla-settings/src/lsp.rs` is the bring-your-own registry. Its only production reader is the
  GDD `lsp_gate` (`crates/hylla-mcp/src/tools/gdd.rs:3740`), which checks a registration ROW exists and
  never resolves or spawns the binary. Ingest never reads the registry. `hylla lsp` exists to lift the
  GDD gate.
- The app's LSP code is vendored terax editor code; `lsp_detect` there is the only server detection
  anywhere, used only by the CodeMirror editor.
- **bage already has what is needed:** the pinned v0.8.7 exports `definition`, `type_definition`,
  `prepare_call_hierarchy`, `outgoing_calls`, `await_ready` and `LspPool`, added for cascade 24. Hylla
  calls none of them.

## 2. Git history

- A working LSP ingest existed and was deleted: the Go-era gopls client used
  `textDocument/definition` and `textDocument/references`, behind a type-index-first composite
  resolver (2025-12-28 to 2026-04-08). Moved aside `5adf9245` (2026-05-18), purged `06b64cd8`
  (2026-07-07).
- **Same day, the deferral, `f6abaa76` (2026-07-07, `docs/MVP_BUILD_PLAN.md`, "Orchestrator
  rulings"):** "LSP reference edges: DEFERRED past MVP ... a fast-follow, not slice one. (Planner
  recommendation accepted...)". The planner's own fork text admitted this overrode SPEC's "LSP required
  from day one". No developer ruling is recorded.
- `961c1f20` (2026-07-18) rewrote SPEC to call tree-sitter-static "a REAL fallback tier", made LSP
  "trusted repos only ... layered on top", and marked "Track Xf (DL-45, cross-file edges) COMPLETE".
- No Rust LSP ingest client was ever written: `git log --all -S` for the request names and LSP client
  crates returns zero commits.

## 3. Cascade records

- **Cascade 24 (lsp-ingest), 32 records, zero builders ran, closed by developer ruling 2026-09-11.**
  Its planned seam was wrong for the largest gap (bage dropped the names calls resolve through; the
  Ambiguous seam was an import seam), later fixed in bage v0.8.5. Probes LI-P1 ("ZERO calls
  relation_kind anywhere") and LI-P2 (call hierarchy via real rust-analyzer and tsserver, "NEVER
  produced a wrong callee") completed. Plan-QA refuted twice, every round on the Opus fallback. The
  seal never passed; all 13 build nodes ended closed. The closure had no successor, so LSP ingest had
  no owner for three days.
- **Cascade 52 (lsp-ingest), 128 records, all pending, zero builders.** Capped and superseded; 17
  refuted, 12 supported, 18 unrun plan-QA; seal blocked by 20 twins. **Its design keeps static-only
  ingest legal**: "non-LSP ingest stays static"; "Explicit static ingest remains declarable on every
  surface", with the default-mode fork unresolved.

## 4. Docs

- DL-40 (2026-07-14) said the LSP edge-resolution lane becomes "new plan unit(s)"; that unit never
  reached the execution plan. DL-40c directed maximising static edges as the untrusted default, and
  that became the only work.
- DL-250 (2026-08-31) ruled LSP "MVP and REQUIRED" but framed the static resolver as never producing a
  false edge and "the graph is NOT currently wrong" — LSP as a recall improvement.
- HANDOFF rewrite `25e40847` (2026-09-10) removed every LSP line; LSP returned only as a planning entry
  on 2026-09-14.
- SPEC still permits a static-only graph: INV-063 (LSP tier "trusted repos only"), INV-183 ("A missing
  language server degrades EDGES, never NODES"), INV-191 (required, but its falsifier covers only the
  warning wording).
- DL-337 item 5 ("unlisted resolve statically") conflicts with DL-345 ("FAILS LOUDLY ... Static
  resolution alone never counts as a complete graph").

## 5. Root cause

1. The deferral was an orchestrator decision against SPEC, on day zero, the same commit set that
   deleted the working gopls ingest.
2. The fallback was declared finished, so static edges read as done and LSP as optional.
3. The follow-up ruling never became a plan unit, so the work had no owner and could not be found
   missing.
4. No oracle can fail without LSP: falsifiers check for false edges or warning text; acceptance asserts
   LSP ADDS edges over a static control, never that ingest REFUSES without a server.
5. Planning never converged and the process closed rather than repaired.
6. The shipped registry and CLI gave false comfort: LSP support existed in name only.

## 6. Oracles that would fail today

- **A. Cross-file edges come from the language server.** A real multi-file Rust fixture with a
  type-directed call across files and a trait/dyn call, ingested through the production pipeline
  against real libsql with a real server; assert the exact `calls` edges exist with language-server
  provenance and that no cross-file edge for a server-resolved language has static provenance. A
  falsifier that skips the server must go RED on missing edges.
- **B. Ingest fails loudly when a detected language's server is absent.** No registration: typed error
  naming the language and expected server, zero mutation, no snapshot. A registration whose command
  does not resolve on PATH: the same refusal (closing the row-presence hole). A server that never
  becomes ready: a typed readiness-deadline refusal. Positive control: with the real server, the same
  ingest succeeds. Detection must live in the ingest path, not the editor.
- Both are RED today. Before either lands, DL-337 item 5 versus DL-345 needs resolving on the record,
  and cascade 52's contracts that permit static-only completion need re-scoping.
