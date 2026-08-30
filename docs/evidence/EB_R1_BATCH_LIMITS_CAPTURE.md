# EB_R1_BATCH_LIMITS_CAPTURE — primary-source backing for the shipped embedding batch defaults

Artefact demanded by `docs/cascades/03-2026-08-10-emb-batch/EB-B1e.json` acceptance clause 7:
both shipped default values must be readable out of quoted primary text retained here.

Access date for every retrieval below: **2026-08-30**.

## VERDICT SUMMARY

| Shipped value | Location | Verdict |
| --- | --- | --- |
| `max_batch_tokens = 300000` | `crates/hylla-config/src/batch_budget.rs:34` | **CONFIRMED** — two independent primary sources |
| `max_batch_items = 2048` | `crates/hylla-config/src/batch_budget.rs:35` | **CONFIRMED** — two independent primary sources, one machine-readable (`maxItems: 2048`) |

**NO DISAGREEMENT FOUND.** No shipped constant contradicts a primary source.

Marked UNVERIFIED and NOT inferred: OpenRouter's own documentation of these limits (see
UNVERIFIED section); any per-request BYTE ceiling; the live accept-vs-control probe results
recorded in EB-R1, which were not re-executed in this session.

## SHIPPED VALUES — re-derived from real bytes

Command:

```
grep -n "300000\|2048\|max_batch" crates/hylla-config/src/batch_budget.rs
```

Relevant output:

```
34:max_batch_tokens = 300000
35:max_batch_items = 2048
39:const TOKENS_KEY: &str = "embeddings.batch.max_batch_tokens";
118:        assert_eq!(items.value, 2048);
220:        assert!(!rust_only.contains("300000"));
221:        assert!(!rust_only.contains("2048"));
```

The values live inside the shipped definition asset, not in Rust:

```rust
// crates/hylla-config/src/batch_budget.rs:32-36
pub const EMBED_BATCH_DEFAULTS_TOML: &str = "\
[embeddings.batch]
max_batch_tokens = 300000
max_batch_items = 2048
";
```

`:214-222` (`the_definition_asset_holds_the_only_numbers`) mechanically asserts the module's Rust,
with the definition string removed, contains neither `300000` nor `2048`.

## PRIMARY SOURCE 1 — OpenAI, official OpenAPI specification (PRIMARY)

- Repository: `openai/openai-openapi`, default branch `main`
- Commit pinned: `690521b1753dce0c6d6b275f583d22537679cff9`, committer date `2026-08-29T01:36:12Z`
- Retrieved from: `https://raw.githubusercontent.com/openai/openai-openapi/690521b1753dce0c6d6b275f583d22537679cff9/openapi.yaml`
- SHA-256 of retrieved file: `959ef977e1351b7cae23e261fd868dada9c4dd1c95c14bcd0241f9a692b76c6e`
  (byte-identical to the `main` and `master` branch heads retrieved the same day)
- Schema reached from the endpoint: `/embeddings` `post` `operationId: createEmbedding` at `:4464-4475`
  `$ref: "#/components/schemas/CreateEmbeddingRequest"`; that schema begins at `:34288`.

Verbatim, `openapi.yaml:34294`, the `input` property description of `CreateEmbeddingRequest`
(quoted exactly, including the source's own doubled internal spaces):

> "Input text to embed, encoded as a string or array of tokens. To embed multiple inputs in a single request, pass an array of strings or array of token arrays. The input must not exceed the max input tokens for the model (8192 tokens for all embedding models), cannot be an empty string, and any array must be 2048 dimensions or less. [Example Python code](https://cookbook.openai.com/examples/how_to_count_tokens_with_tiktoken) for counting tokens. In addition to the per-input token limit, all embedding  models enforce a maximum of 300,000 tokens summed across all inputs in a  single request."

Machine-readable corroboration in the same schema — all three array arms of the `oneOf`:

```yaml
# openapi.yaml:34302-34306
            - type: array
              title: array
              description: The array of strings that will be turned into an embedding.
              minItems: 1
              maxItems: 2048
```

`maxItems: 2048` recurs at `:34315` (array of integers) and `:34324` (array of integer arrays).

This source states all three bounds a batch planner needs:

- per-item token bound: **8192**, "for all embedding models"
- items per request: **2048**
- aggregate tokens per request: **300,000**

## PRIMARY SOURCE 2 — Microsoft, Azure OpenAI quotas and limits (PRIMARY)

Relevant because OpenRouter routes `openai/text-embedding-3-small` to TWO upstream providers, so
the OpenAI spec alone does not cover our canonical route's whole surface (see ROUTING below).

- URL: `https://learn.microsoft.com/en-us/azure/ai-foundry/openai/quotas-limits`
- Title: "Azure OpenAI in Microsoft Foundry Models Quotas and Limits - Microsoft Foundry | Microsoft Learn"
- Page metadata from the retrieved document: `ms.date: 2026-08-20`, `updated_at: 2026-08-20T22:12:00`,
  `git_commit_id: a7293ab57b2b33653cae505e60a79a37643d6c7f`

Verbatim rows from the "Quotas and limits reference" table:

> "| Maximum number of inputs in array with `/embeddings` | 2,048. |"

> "| Maximum tokens per `/embeddings` request (sum across all inputs) | 300,000. |"

The same page carries the caveat, verbatim:

> "Quota limits are subject to change."

## ROUTING — why both sources are needed for our canonical route

OpenRouter's own model endpoints API, retrieved 2026-08-30 from
`https://openrouter.ai/api/v1/models/openai/text-embedding-3-small/endpoints`, reports two
serving endpoints for the model id we declare:

```
"provider_name":"Azure"
"provider_name":"OpenAI"
"context_length":8192
"context_length":8192
```

Both endpoints report `context_length` 8192, matching the per-item bound in Source 1. Because
OpenRouter may serve either upstream, the aggregate and item caps that apply to our canonical
route are the intersection of Sources 1 and 2 — and both sources state the same two numbers.

## UNVERIFIED — recorded, not inferred

1. **OpenRouter does not publish these limits in the pages retrieved.** Two OpenRouter documentation
   pages were fetched on 2026-08-30:
   - `https://openrouter.ai/docs/api-reference/embeddings` — states only that "Each model has a
     maximum input length (context window)" and that "Texts exceeding this limit will be truncated
     or rejected"; no numeric item, per-input, or aggregate limit found.
   - `https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request` — the
     `input` parameter is described verbatim as "Text, token, or multimodal input(s) to embed", with
     no stated maximum number of inputs, tokens per input, or total tokens per request.

   This is a NEGATIVE result over two pages, not a proof of documentation-wide absence. Operational
   consequence: on our canonical route the applicable numbers are relayed upstream limits and are
   not contractual on OpenRouter's side; they can change without an OpenRouter changelog entry.
   Any declaration relying on them needs an event-based re-evaluation trigger.

2. **Per-request BYTE ceiling on any route** — not stated in any source retrieved here. Treat as
   unknown, NOT as absent.

3. **Live accept-vs-control probe (2048 accepted / 2049 refused; 296,960 tokens accepted /
   327,680 refused)** — recorded in `docs/cascades/03-2026-08-10-emb-batch/EB-R1.json` outcome text.
   NOT re-executed in this session; no request was issued to any provider. That prose is
   corroboration, never the instrument for this capture. This capture discharges the clause from
   documentation alone.

4. **`platform.openai.com` API reference pages returned HTTP 403** to automated retrieval on
   2026-08-30. The OpenAI-authored `openapi.yaml` in `openai/openai-openapi` was used instead; it is
   equally PRIMARY (OpenAI's own repository) and is pinned by commit and SHA-256 above.

5. **Ollama openai-compat route** — out of scope for this capture; no limits retrieved.

## REPRODUCIBLE METHOD

```bash
# 1. Shipped values
grep -n "300000\|2048\|max_batch" crates/hylla-config/src/batch_budget.rs

# 2. Resolve the OpenAI spec's current commit and pin it
gh api repos/openai/openai-openapi --jq '.default_branch'
gh api repos/openai/openai-openapi/commits/main --jq '.sha + " " + .commit.committer.date'

# 3. Retrieve the spec at that exact commit and hash it
curl -sS -o openai-openapi.yaml \
  https://raw.githubusercontent.com/openai/openai-openapi/<SHA>/openapi.yaml
shasum -a 256 openai-openapi.yaml

# 4. Locate the limits and the endpoint that consumes the schema
grep -n "300,000\|maxItems: 2048\|2048 or less" openai-openapi.yaml
grep -n "CreateEmbeddingRequest\|  /embeddings:" openai-openapi.yaml

# 5. Confirm which upstreams serve the model on our canonical route
curl -sS https://openrouter.ai/api/v1/models/openai/text-embedding-3-small/endpoints
```

Azure and OpenRouter documentation pages were retrieved by HTTP fetch of the URLs cited above.

A re-run may retrieve a NEWER OpenAI commit; the pinned SHA and file hash recorded here are what
these quotes were read from. If a future retrieval shows different numbers, that is a finding
against the shipped definition, not a reason to edit this capture.
