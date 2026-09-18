# How the founding ingest model was lost (2026-09-18)

Research subagent report (cas_research, read-only), landed from its hand-back. Every commit is authored "Evan
Schultz" because orchestrator commits run under his identity, so "who" is read from commit and doc text. INFERENCE
is marked.

**Verdict:** lost through a traceable chain: an orchestrator ruled a scope fork against the SPEC on day zero
(2026-07-07); governing docs were then amended to match the code that got built; the one correct gap ruling
(DL-40, "LSP lane = new plan unit(s)") never became a unit; the constitution turned a description of what shipped
("frontier widens to {contains,imports}") into a MUST.

## Drift timeline
- D0 2025-11-20 `d726cd0f` PLAN.md (developer): ":17 TreeSitter (CST) + LSP (gopls)"; ":221 code.depends_on ...
  targets are resolved via LSP"; ":606-607 Level 0: SCCs with no outgoing edges ... Level n ... dependencies all at
  lower levels"; ":613 if level 0 code is changed ... ALL code blocks that are its parent or depend on it will have
  their summaries updated ... all the way to the top, the project level!"; ":878 BOTH content and summaries of
  code.Block's get embeddings"; ":704 If TreeSitter/LSP fail ... abort the run". Paper in the same commit.
- D1 2026-05-09 `274bf2de` SPEC synthesis: first "falls back to grammar-walk for languages without" an LSP.
- D2 2026-05-12 `82a9eded` developer: "Without LSP-equivalent resolution, the dep graph is wrong." / "Hard rule:
  every language-adapter drop ships ALL TIERS + LSP integration from day one."
- D3 2026-07-07 `f6abaa76` MVP_BUILD_PLAN.md "# Orchestrator rulings": "LSP reference edges: DEFERRED past MVP ...
  (Planner recommendation accepted; consistent with LESSONS §6 ...)". The cited LESSONS doc (`0a8e0040`) contains
  no LSP mention. Enrichment context fixed as containment children — mechanical origin of "levels became
  containment" (INFERENCE).
- D4 2026-07-12 `34f404e1` HYLLA.md written from the plan: "grounded in ALL containment children"; "R5: frontier
  widens to {contains,imports}".
- D5 2026-07-14 DL-40: shipped ingest is the static FALLBACK tier; "LSP-edge-resolution lane = new plan unit(s)" —
  never created; only DL-40c (static edges) got units.
- D6 2026-07-18 `961c1f20` SPEC §1.1.11 amended "matching shipped XH": tree-sitter-static "a REAL fallback tier";
  "Track Xf (cross-file edges) COMPLETE".
- D7 2026-08-11 `58d612b4` rebuilt SPEC: INV-183 "missing language server degrades EDGES"; INV-094 "descendants
  are never re-enriched".
- D8 2026-08-31 DL-250 restates why static is not enough.
- D9 2026-09-07 `73a921a0` HYLLA §10 state note became a MUST: "The dependency set is {containment, imports}".
- D10 2026-09-10 `25e40847` handoff rewrite removed 13 LSP lines, added 0.
- D11 2026-09-14 cascade 52 root: "non-LSP ingest stays static" (a trust clause re-read as a mode; INFERENCE).
- D12 2026-09-17 DL-337 ("Your recs"), item 5 "unlisted resolve statically", above DL-345 with no supersession.

## Structural causes (ranked)
1. Orchestrator/planner rulings on foundation scope against a ratified SPEC (D3); DL-337 item 10 makes this
   standing policy. 2. Normative docs amended to match shipped code (D6, D9). 3. Gap rulings with no owner (D5,
   D10). 4. Secondary docs given precedence; argument from silence (D3). 5. Phrases reused out of context;
   summaries of summaries (D4, D11; INFERENCE). 6. Unmarked contradictions in the append-only log (DL-40b before
   DL-250; DL-337 item 5 before DL-345). 7. The "level" homonym. 8. No oracle that fails without LSP. 9. Bulk
   ratification.

## Other founding requirements absent or distorted
A calls/uses_type/implements edges — VERIFIED ABSENT. B package/project nodes and summaries — VERIFIED ABSENT.
C callee summaries in the enrichment context — VERIFIED ABSENT. D re-summarising reverse dependents up to the
project — docs VERIFIED ABSENT, code UNVERIFIED. E external-dependency docs as enrichment context — VERIFIED ABSENT.
F LSP failure aborts ingest — absent. G code blocks embed content AND summary (PLAN.md:878) vs DL-319/328
summary-only in FULL mode — the developer ruled 2026-09-17 (Q11) that function-level units embed content and
containers embed only summaries.

## Safeguards proposed
1 docs/FOUNDATIONS.md of verbatim developer words with sources. 2 A foundation test binary, red today, never
ignored; the known-red list only shrinks (APPROVED 2026-09-18, cascade 65). 3 No orchestrator/planner ruling on a
foundation; no bulk approval. 4 Block state-to-norm edits without a developer quote. 5 Every DL naming unbuilt work
names its owner. 6 Supersession markers in the DL log. 7 "tier" = containment, "level" = dependency depth.
