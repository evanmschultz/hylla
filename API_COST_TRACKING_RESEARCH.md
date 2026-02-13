# API Cost Tracking Research (OpenAI, Anthropic, OpenRouter, Together.ai)

Date: 2026-02-07

## Why this matters for Hylla

Hylla already enforces enrichment budgets and model allowlisting, but today it does not persist provider token/cost telemetry per API call.

Current state in repo:

- `internal/core/enrichment.go`: summary and embedding results include text/vectors + model, but no usage/cost fields.
- `internal/ingest/enrichment/service.go`: tracks prompt token budgets for guardrails, not billing telemetry.
- `resources/llm/structured_models.json`: tracks structured-output support, prompt caching notes, and context windows, not per-model pricing.

This blocks:

- Accurate expense tracking.
- Reliable cost/performance comparisons across provider/model pairs.
- Forecasting run costs before large ingests.

## Provider findings: can cost come directly from response JSON?

| Provider | Token usage in response JSON | Cost in response JSON | Separate cost API |
|---|---|---|---|
| OpenAI | Yes (`usage` in Responses/Embeddings) | No direct cost field in response objects | Yes (`/v1/organization/usage/*` and `/v1/organization/costs`) |
| Anthropic | Yes (`usage` in Messages; includes cache fields when relevant) | No direct cost field in message response | Yes (Admin Usage and Cost API) |
| OpenRouter | Yes (`usage`) | Yes (`usage.cost` and generation cost endpoints) | Yes (Generation + Credits APIs) |
| Together.ai | Yes for chat (`usage`) | Not shown in response examples | No clear per-call cost field in response docs reviewed |

## Detailed findings

### OpenAI

What is available in response JSON:

- Responses API returns token usage fields (`input_tokens`, `output_tokens`, `total_tokens`, details including cached/reasoning breakdowns).
- Embeddings response includes usage token counts.
- No response-level billed dollar field is shown in these response objects.

How to get cost:

- OpenAI provides organization usage endpoints and an organization costs endpoint:
  - `GET /v1/organization/usage/completions`
  - `GET /v1/organization/costs`
- These are the authoritative billing sources, but they are account-level reporting APIs rather than per-response billed fields.

References:

- Responses API reference: https://platform.openai.com/docs/api-reference/responses/object
- Embeddings API reference: https://platform.openai.com/docs/api-reference/embeddings/object
- Organization usage/cost APIs: https://platform.openai.com/docs/api-reference/usage/completions

### Anthropic

What is available in response JSON:

- Messages responses include usage token counts.
- Anthropic docs/examples show caching-related usage fields (for cache creation/read token accounting).
- No direct per-response cost field is documented in the messages response payloads reviewed.

How to get cost:

- Anthropic exposes Admin Usage and Cost APIs (workspace/org reporting).
- This is better for reconciliation/authoritative billing than local estimates.

References:

- Messages examples (usage fields): https://docs.anthropic.com/en/api/messages-examples
- Admin API overview (Usage and Cost): https://docs.anthropic.com/en/api/admin-api
- Pricing guidance: https://docs.anthropic.com/en/docs/about-claude/pricing

### OpenRouter

What is available in response JSON:

- OpenRouter chat/completions can include rich usage accounting.
- When usage inclusion is enabled, docs show `usage.cost` and detailed cost/token breakdown fields.
- Embeddings examples also show `usage.cost`.

How to get cost:

- OpenRouter also provides generation/credits APIs with explicit cost fields (`total_cost`, upstream cost fields), useful for reconciliation and audits.

References:

- Usage accounting: https://openrouter.ai/docs/use-cases/usage-accounting
- API reference overview: https://openrouter.ai/docs/api-reference/overview
- Embeddings API (shows usage cost): https://openrouter.ai/docs/api-reference/embeddings-api
- Credits and usage APIs: https://openrouter.ai/docs/api-reference/credits-and-usage

### Together.ai

What is available in response JSON:

- Chat response examples include `usage` with prompt/completion/total token counts.
- I did not find a documented per-call billed cost field in Together response examples reviewed.

How to get cost:

- In the reviewed docs, cost appears to be derived from model pricing + usage rather than returned as per-response `cost`.
- This implies Hylla should treat Together as “token usage available, billed cost computed”.

References:

- Chat completions reference/example: https://docs.together.ai/reference/chat-completions-1
- Embeddings reference/example: https://docs.together.ai/reference/embeddings-1
- Models reference (for model metadata): https://docs.together.ai/reference/models-1

## Research questions answered

### 1) Can we depend on provider responses alone for exact cost?

- No, not across all providers.
- Only OpenRouter clearly documents response-level cost fields.
- OpenAI/Anthropic require separate billing/usage reporting APIs for authoritative cost.
- Together appears to require token-based computation from pricing metadata.

### 2) Should Hylla prefer provider usage tokens or local tokenization for billing?

- Prefer provider-reported usage tokens whenever present.
- Use local tokenization only as fallback/estimation.
- Local tokenization is useful for prompt guardrails and forecasts, but not authoritative billing.

### 3) How should prompt caching be handled in cost math?

- Track cache-related usage fields separately (cache read vs cache write/create tokens).
- Do not collapse into one “input token” bucket; cache tokens are often priced differently.

### 4) What is the safest approach for model cost drift over time?

- Snapshot pricing metadata with an `effective_from` date and source URLs.
- Use response `model` identity + call timestamp to select pricing.
- Add reconciliation jobs against provider billing APIs where possible.

## Recommended Hylla strategy

## Decision

Use a hybrid model:

1. Capture provider usage metadata on every summary/embedding call.
2. Use provider-reported response cost where available (OpenRouter).
3. Compute estimated cost for providers without response cost (OpenAI/Anthropic/Together) using versioned model pricing metadata.
4. Reconcile periodically with provider billing/cost APIs (OpenAI + Anthropic at minimum).

This gives immediate per-call visibility plus long-run billing accuracy.

## Data model additions (conceptual, no code yet)

Add normalized usage/cost telemetry per LLM call:

- `provider_ref`
- `provider_type`
- `interface` (summary/embedding)
- `model_requested`
- `model_reported`
- `request_id` / provider response id
- Token fields:
  - `input_tokens`
  - `output_tokens`
  - `total_tokens`
  - `cache_read_tokens`
  - `cache_write_tokens` (or cache creation)
  - `reasoning_tokens` (if available)
- Cost fields:
  - `cost_source` (`provider_response`, `computed`, `reconciled`)
  - `cost_usd`
  - `cost_components` (input/output/cache/reasoning/other)
  - `pricing_version`
  - `pricing_effective_from`
- Audit:
  - `run_id`
  - `repo_ref`
  - `node_id` / node type
  - timestamp

## `structured_models.json` expansion proposal

Keep current structured-output allowlist role, and add optional pricing metadata:

- `pricing` (per model or wildcard entry):
  - `currency` (USD)
  - `unit` (per_1m_tokens or provider-specific)
  - `input`
  - `output`
  - `cache_read`
  - `cache_write`
  - `reasoning`
  - `embedding_input`
  - `effective_from`
  - `effective_to` (optional)
- `pricing_sources` (official links)
- `pricing_confidence` (`authoritative`, `derived`, `estimated`)

Important: this file then becomes both capability + pricing metadata, so it should stay evidence-driven with dated sources.

## Cost rollups to support decisions

For model comparison and budget optimization, store rollups by:

- Provider/model.
- Ingest run.
- Node type (`block`, `package`, `project`).
- Operation type (`summary`, `embedding`).
- Time window (daily/weekly/monthly).

Key derived metrics:

- Cost per enriched node.
- Cost per 1k lines of code ingested.
- Cost per quality band (when paired with summary quality eval signals).
- Cache savings rate.

## Risks and mitigations

- Price changes break estimates:
  - Mitigation: dated pricing snapshots + reconciliation jobs.
- Provider/model aliases obscure pricing:
  - Mitigation: persist requested model and reported model.
- Missing usage fields on transient failures:
  - Mitigation: mark as `cost_source=unknown`, backfill from billing reports where possible.

## Practical rollout (no-code planning)

1. Define normalized usage/cost schema and persistence location.
2. Add telemetry capture at adapter boundaries for summary + embedding calls.
3. Expand `structured_models.json` with pricing metadata and source evidence.
4. Implement cost calculator with provider-specific rules (cache token handling included).
5. Add reconciliation jobs:
   - OpenAI org usage/cost APIs.
   - Anthropic admin usage/cost APIs.
   - OpenRouter generation/credits checks.
6. Expose CLI/MCP reporting for cost and model-comparison analytics.

## Open questions to resolve before implementation

1. Canonical storage location for per-call usage/cost telemetry:
   - new Dgraph type vs embedding into existing ingest task structures.
2. Reconciliation cadence:
   - hourly vs daily; acceptable lag for “final” costs.
3. Pricing governance:
   - who approves pricing-source updates and how they are versioned/released.
4. Attribution policy:
   - how to attribute shared requests (retries, partial failures, copy-forward paths).

## Notes on evidence quality

- Provider response examples and API reference pages were used as primary evidence.
- Where a provider does not expose response-level cost directly, recommendations are based on documented usage fields plus documented billing/cost APIs.

