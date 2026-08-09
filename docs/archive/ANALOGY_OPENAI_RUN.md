> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# Analogy pipeline — OpenAI run (2026-07-07)

Fresh `hylla_link_corpus` run over the 26-concept dogfood corpus
(quantum-information ↔ differential-geometry, two enriched arXiv papers)
using OpenAI models instead of local Ollama. **Zero product-code changes** —
all scaffolding lives in `.hylla/tmp/`.

## Setup

### Models

| Role | Model | Notes |
|---|---|---|
| Judge | `gpt-5.4-mini` | reasoning model; rejects `max_tokens`/`temperature`; `reasoning_effort: "low"` injected per call |
| Prefilter embeddings | `text-embedding-3-large` | 3072 dims, one batched request for all 26 summaries |

### The proxy trick (adapter sends no auth)

`hylla_llm::OpenAiCompat` sends **no `Authorization` header** (built against
local Ollama) and its request bodies are minimal — chat is exactly
`{"model", "messages", "stream": false}`, embeddings `{"model", "input"}`; it
never sends `max_tokens`/`temperature`/`top_p`. So the OpenAI bridge is a
small auth-translating reverse proxy (`.hylla/tmp/openai_proxy.py`,
127.0.0.1:8899 → `https://api.openai.com`) that:

- injects `Authorization: Bearer $OPENAI_API_KEY`;
- injects `reasoning_effort: "low"` into chat bodies (and defensively drops
  `temperature`/`top_p`, renames `max_tokens`→`max_completion_tokens` — never
  triggered, since the adapter sends none of them);
- logs every forwarded request + status + response `usage` + judge reply
  content to `.hylla/tmp/proxy.log` / `proxy_usage.json`.

Verified with a 1-token completion before the run — gpt-5.4-mini replied
`"OK"` with `"reasoning_tokens": 5`, confirming the effort injection took.

### Per-model thresholds (SPEC §1.1.25) + observed cosine distribution

Calibration (`.hylla/tmp/oai_calibrate.py`) embedded all 26 summaries and
computed all 169 cross-domain cosines. Observed `text-embedding-3-large`
distribution (vs the Ollama `qwen3-embedding:8b` distribution in
parentheses, from `.hylla/tmp/d3_pair_scores.json`):

```
p0 = 0.4146 (0.4341)   p25 = 0.2664   p50 = 0.2399   p100 = 0.1375 (0.2349)
49th-highest = 0.2610, 50th-highest = 0.2601
```

The prior Ollama runs' `embed = 0.33` admitted exactly **49** of 169 pairs.
To mirror that candidate budget, the embed threshold was set to **0.2605**
(midpoint between the observed 49th and 50th scores) — picked from the new
model's own distribution, not copied from the Ollama constant (which would
have admitted only 4 pairs here). `budget = 60` so the threshold, not the
budget, is the binding constraint. Judge threshold kept at **0.7** to match
the Ollama configuration (no prior gpt-5.4-mini confidence distribution
existed to calibrate against; the observed one is below).

Passed inline via the tool's `thresholds_toml` param
(`.hylla/tmp/oai_thresholds.toml`):

```toml
["text-embedding-3-large"]
embed = 0.2605
judge = 0.7

["gpt-5.4-mini"]
embed = 0.2605
judge = 0.7
```

### Drive

`./target/release/hylla serve` (stdio MCP, `HYLLA_STORAGE__DB_PATH=
.hylla/dogfood.db`) driven by `.hylla/tmp/oai_link_run.py` over
`.hylla/tmp/mcp_client.py`, tools/call timeout 3600 s,
`embed_base_url = judge_base_url = http://127.0.0.1:8899/v1`.

## Verbatim tool response

Returned after **135.8 s (2.3 min)**:

```json
{
 "jsonrpc": "2.0",
 "id": 2,
 "result": {
  "content": [
   {
    "type": "text",
    "text": "{\"accepted\":14,\"rejected\":35,\"demoted\":0,\"prefilter_considered\":49,\"prefilter_truncated\":false}"
   }
  ],
  "structuredContent": {
   "accepted": 14,
   "rejected": 35,
   "demoted": 0,
   "prefilter_considered": 49,
   "prefilter_truncated": false
  },
  "isError": false
 }
}
```

## Minted edges (verified in the DB) + quality verdicts

All 14 rows below are the complete result of
`SELECT ... FROM edges WHERE kind LIKE '%analog%'` on `.hylla/dogfood.db`
after the run (before it: zero rows). All are `kind=analogous-to`,
`scope=__corpus__`, `confidence_tier=INFERRED`,
`algo_provenance=llm-pairwise-analogy@v0.1.0`, `version_start=1`, open
window. Quality verdicts are my honest read of each pair against the two
papers' summaries; "the bar" = the Go-era
SLOCC-classification ↔ isospectral-set group-orbit analogy.

| # | Pair | Conf | Quality verdict |
|---|---|---|---|
| 1 | slocc-classification ↔ isospectral-set | 0.90 | **STRONG — this is the bar itself.** Coarse equivalence classifying orbits into a finite set of qualitatively distinct classes (GHZ/W classes ↔ five isospectral-set types). Judge rationale (verbatim): "Both concepts describe classifying objects by an invariant under a transformation relation that is weaker than exact equivalence, and both yield a small finite set of qualitatively distinct classes." |
| 2 | slocc-classification ↔ polynomial-killing-field | 0.88 | **STRONG.** Group-orbit structure on both sides: orbits under stochastic-LOCC group action ↔ orbits under two commuting flows on potential space. |
| 3 | separability-criteria ↔ loopgroup-iwasawa-factorization | 0.79 | DEFENSIBLE. Both are the decisive structural decomposition/test for membership (separable vs entangled ↔ admissible vs inadmissible lattice translations). Abstract but real. |
| 4 | slocc-classification ↔ riemann-surface-spectral-curve | 0.78 | DEFENSIBLE. Discrete invariant (genus 2/1/0 ↔ SLOCC class) stratifies the space and dictates which techniques apply. |
| 5 | continuousvariable-gaussian-entanglement ↔ riemann-surface-spectral-curve | 0.78 | WEAK. "Regime determines applicable machinery" is generic; little structural correspondence. |
| 6 | private-states ↔ riemann-surface-spectral-curve | 0.78 | WEAK/STRETCH. "Pass to an extended object (shielded state ↔ double cover) to regain a well-defined quantity" is clever but thin. |
| 7 | slocc-classification ↔ moduli-of-conformal-classes-fundamental-domain | 0.77 | DEFENSIBLE-TO-STRONG. Fundamental domain of a group action parametrizing equivalence classes ↔ SLOCC classes: quotient-by-group-action classification on both sides. |
| 8 | isospectral-set ↔ separability-criteria | 0.74 | DEFENSIBLE. Membership decided by polynomial/spectral data ↔ separability decided by criteria; weaker than #1's version. |
| 9 | slocc-classification ↔ monodromy | 0.74 | DEFENSIBLE. Invariants pinning down which transformations preserve structure. |
| 10 | slocc-classification ↔ weierstrass-elliptic-functions | 0.74 | WEAK. Special functions computing quantities per stratum vs the classification itself — tool vs taxonomy. Overgenerous. |
| 11 | isospectral-set ↔ locc-local-operations-and-classical-communication | 0.74 | DEFENSIBLE. Equivalence structure induced by a restricted operation class ↔ level sets of shared spectral data. |
| 12 | separability-criteria ↔ weierstrass-elliptic-functions | 0.74 | WEAK — likely false positive. A decision procedure vs closed-form special functions; no real role correspondence. |
| 13 | continuousvariable-gaussian-entanglement ↔ sinhgordon-equation | 0.72 | WEAK. Both "infinite-dimensional/PDE extensions of a finite theory" at best. |
| 14 | clifford-torus-cmc-tori ↔ entanglement-witness | 0.72 | WEAK — likely false positive. Extremal special object vs detection observable. |

None are lexical cognates — the corpus has no shared slugs across domains,
and the top edges are genuine role analogies. Honest scorecard: **2 strong,
6 defensible, 6 weak** at judge ≥ 0.7. The weak tail sits at 0.72–0.78,
suggesting a gpt-5.4-mini judge threshold nearer **0.8** (which would keep
7: #1–4, #7–8 and #5/#6 at 0.78 are the boundary cases) — a per-model
calibration datum for `docs/DEPENDENCIES.md`-style records. Observed judge
confidence distribution across all 49 pairs: min 0.61, median 0.86, max
0.97; 31/49 judged not-analogous; 4 judged analogous below 0.7
(0.61–0.66) and correctly rejected.

Per-pair verdicts + rationales reconstructed from the proxy log are in
`.hylla/tmp/oai_verdicts.json` (11/14 exactly cross-validated against DB
confidences; 3 mid-rank pairs could not be zip-aligned because the
calibration embeddings and the run's own embed call differ slightly —
OpenAI embeddings are not bit-deterministic across calls, which reordered
ranks in the 0.28–0.30 band; the DB rows above are authoritative).

## Comparison vs the two Ollama runs

| | Ollama run 1 (budget 60) | Ollama run 2 (budget 12) | OpenAI run (49 pairs) |
|---|---|---|---|
| Embed / judge | qwen3-embedding:8b / qwen3.6:27b | same | text-embedding-3-large / gpt-5.4-mini |
| Embed threshold | 0.33 (admits 49/169) | 0.33 | 0.2605 (admits 49/169) |
| Outcome | client timeout at 120 s, no response captured | **error after 24.1 min** | 14 accepted / 35 rejected in 135.8 s |
| Edges minted | 0 | 0 | **14** |

The prior "0 edges, unclear cause" is now clear from
`.hylla/tmp/d3_link_run12.log` (verbatim):

```
[stderr] ... WARN ... response error id=3 error=ErrorData { code: ErrorCode(-32603),
message: "llm response decode error: analogy judge response: key must be a string at line 1 column 2", data: None }
returned after 1443.8s (24.1 min)
```

**Ollama's zero edges was neither a correct-rejection nor a
threshold-calibration artifact.** Both Ollama runs died before completing
the judge stage: run 1 on the client-side 120 s timeout, run 2 on a judge
JSON decode error ("key must be a string at line 1 column 2" — qwen3.6:27b
emitted a `{` followed by a non-string key, i.e. malformed JSON), which
aborts the whole batch by design (`judge_pairs` propagates the first
`LlmError`; nothing partial is persisted). The prefilter calibration was
fine on both sides — both admitted the same 49-pair candidate set, and both
embedders rank slocc↔isospectral near the top (Ollama #2 at 0.4282, OpenAI
#2 at 0.3766). The new evidence shows the same pipeline, same concepts,
same candidate budget mints 14 edges with the bar analogy accepted at 0.90
— the local-Ollama failure was judge output quality (malformed JSON) plus
latency (~2 min/pair vs 1.7–12.5 s/pair), exactly the dev's suspicion.
What the OpenAI run does NOT confirm is Ollama's *verdict* quality — qwen3.6
never got to issue a parsed verdict, so there is no signal it would have
rejected these pairs.

## API cost

Measured at the proxy from response `usage` fields
(`.hylla/tmp/proxy_usage.json`), priced per the verified digest
(gpt-5.4-mini $0.75/$4.50 per 1M in/out; text-embedding-3-large $0.13/1M):

| | Calls | Input tok | Output tok (reasoning) | Cost |
|---|---|---|---|---|
| gpt-5.4-mini (49 judges + 1 probe) | 50 | 9,790 | 10,326 (3,769) | $0.0538 |
| text-embedding-3-large (run embed) | 1 | 1,609 | — | $0.0002 |
| **Total** (+ calibration embed ≈ $0.0002) | | | | **≈ $0.055** |

The full 49-pair run alone ≈ **$0.053**. Reasoning tokens at
`reasoning_effort: "low"` were ~37% of output.

## Ergonomics observations (rebuild-relevant)

Cross-reference `docs/LLM_PARALLELISM_AUDIT.md` (sibling audit, in flight —
it carries the detail; headlines only here):

- **No auth support in `OpenAiCompat`** — the adapter cannot send an
  `Authorization` header, so any hosted OpenAI-compatible provider requires
  an out-of-process proxy. A per-instance bearer-token option is the gap.
- **Sequential judging** — 49 judge calls ran strictly serially (135.8 s
  wall; per-call 1.68–12.46 s from the proxy log). Bounded concurrency
  (§ concurrency rules) would cut this near 10× at zero cost.
- **No retry/backoff and batch-fatal errors** — one malformed judge reply or
  transient 429 aborts the entire batch with nothing persisted (this is
  exactly how Ollama run 2 spent 24 min to produce nothing). A per-pair
  retry + skip-and-report path would have salvaged it.
- **Rejected verdicts are not surfaced** — `VerdictOutcome.rejected` exists
  "for precision eval" (SPEC §4.3.2) but the MCP response carries only
  counts; rationales/confidences of rejected (and accepted) pairs are
  dropped. This run recovered them only by logging response bodies at the
  proxy.
- **No usage/cost accounting** — the adapter discards the `usage` field;
  cost had to be metered at the proxy.
- **Embedding nondeterminism matters for threshold calibration** — two
  embed calls over identical inputs produced slightly different cosines,
  reordering ranks within ~0.02. Calibrating on one call and running on
  another is fine for a threshold-with-headroom, but exact-N admission is
  not reproducible.
