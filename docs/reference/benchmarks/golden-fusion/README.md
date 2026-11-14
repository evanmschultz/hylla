# Golden-fusion tuning run — `hylla_query`'s part weights on the golden set

**The result:** the shipped weights are MEASURED here, not tuned.

- Held out: only the two points the folds chose were scored on queries they were not chosen
  on, and neither beat the shipped defaults there.
- On all 40 queries: 302 of the 372 grid points score ABOVE the shipped point. The defaults
  are not the best setting on this set; this run does not show that any setting generalises
  better.

## What ran

The harness that ran this set is removed. Its inputs (corpus, queries, judgments, grid and
declarations) are in git history at commit e1b45f0b3, under
`crates/hylla-bench/tests/fixtures/golden/`.

- **Corpus:** a 14-file Python package (`minic`, a toy compiler) written for this set.
- **Ingest:** Hylla's real `hylla ingest repo`, `--mode embeddings`, `--type code`,
  `--prompt-profile default`, in a throwaway git repo and data dir.
  - 14 files, 492 nodes, 443 edges; `unserved_languages` empty (the Python server ran).
  - 52 function-level units embedded; containers embed nothing (no summaries exist).
- **Route:** OpenRouter `openai/text-embedding-3-small`, 1536 dimensions, exact search
  (`openrouter.route.toml`). The key came from the environment only.
- **Queries:** 40, judged per file (`queries.tsv`, `qrels.txt`).
  - `lex01`–`lex20` name an identifier.
  - `sem01`–`sem20` describe behaviour in other words.
- **Metrics:** ndcg@5, recall@5, mrr@5. Depth 5, because 10 of 14 files would rank most
  of the corpus.
- **Grid:** `grid.json` — keyword, vector and graph weight each in {0, .25, .5, .75, 1};
  hop decay in {.25, .5, .75}. 372 points; 3 that weigh nothing were skipped.
- **Graph part:** direction `out`, 1 hop, 200 nodes, 5 seeds — the shipped defaults.

## Results (ndcg@5)

| Setting (keyword, vector, graph) | all | lex | sem |
| --- | --- | --- | --- |
| Keyword only, structural ingest | 0.738 | 1.000 | 0.476 |
| Shipped defaults (1, 1, 0.5) | 0.732 | 0.949 | 0.514 |
| Best grid point (0.25, 1, 0) | 0.773 | 0.923 | 0.623 |

- The whole grid spans 0.719 to 0.773.
- Vector only (0, 1, 0) scores 0.756; keyword plus graph (1, 0, 0.5) scores 0.742.

## Does the best point generalise? No

The two-fold check picks a point on half the queries and scores it on the other half.

| Chosen on | Chosen point | Held-out, chosen | Held-out, shipped |
| --- | --- | --- | --- |
| odd positions | (1, 0.75, 0.25), decay 0.25 | 0.715 | 0.738 |
| even positions | (0, 0.25, 0), decay 0.25 | 0.680 | 0.726 |

In both folds the shipped defaults beat the tuned point on queries the tuning never saw.

## What the numbers say

1. **Weight differences are inside the noise of a 40-query set.** Do not change the
   shipped defaults on this evidence.
2. **The vector part is weak on this corpus, and that is the model, not the wiring.**
   - Measured directly on the route: for sem19 ("what happens when an unknown character
     appears in the input"), `tokenize` scores cosine 0.11 and `Parser.program` 0.28.
   - Raw code embeds far from plain-English questions. Summaries would help, but this
     ingest has none: summary generation is not reachable from `hylla ingest` today.
3. **The vector part barely separates candidates.** Cosine maps onto the shared range as
   (1 + cos) / 2 × 10 (`hylla-search` `normalize_cosine`). In the best run, 760 of
   the 800 served nodes carry a vector score, and every one sits between 5.1 and 8.0,
   while a keyword miss scores 0.
   The vector weight has to be large before it moves a ranking.
4. **Identifier queries are saturated by keyword alone** (1.000). Adding any other part
   can only cost them, so the set rewards low keyword weight less than it looks.

## Limits

- One small corpus, one language, one embedding model, no summaries.
- Hosted embeddings are not bit-stable: across four runs the shipped point scored
  0.7317 three times and 0.7321 once. The best point and both folds' chosen points did
  not move.
- The manifests record commit `025ea48d3` with `dirty: true`. The uncommitted changes
  were one test and a doc comment in `hylla-mcp` and this evidence directory; the
  harness, ingest and query code were the commit's own.
- The shipped-defaults point is `openrouter.json`. Nothing now holds it to the shipped
  defaults: if a default moves, these numbers no longer describe it.
- The TREC `score` column is the fused score. An exact-name match ranks above higher
  scores (tier first), so the column is not monotone in rank. The rank is authoritative.

## Files

- The run's two commands are in git history at commit d581aed17, in `run.sh` in this folder.
- The 2026-09-28 run's raw outputs (the keyword baseline, each command's summary,
  `sweep/sweep.json`, and the `declared/` and `best/` manifests listing every served node per
  query with its keyword, vector and graph score) are in git history at commit a9341a4e4, under
  `docs/reference/benchmarks/golden-fusion/runs-2026-09-28/`. The tables above hold the results.
