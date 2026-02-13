# Cost Tracking Plan (Structured Models + Tier/Cache-Aware Billing)

Date: 2026-02-07

## Goal

Track per-call and reconciled LLM costs accurately enough to:

- estimate spend,
- compare model quality vs spend,
- optimize for best outcomes per dollar,
- keep pricing metadata current in CI.

## Executive Position

- Keep `resources/llm/structured_models.json` as the single metadata source of truth.
- Add explicit billing metadata sections to it (`mode_matrix`, `usage_field_map`, `rate_cards`, `billing_policy`).
- Use a dual ledger:
  - `estimated_cost` from response usage + configured rate card,
  - `reconciled_cost` from provider billing/usage report APIs.

## Research Scope Completed

Completed on 2026-02-07:

- reviewed provider docs for Anthropic, OpenRouter, Together.ai (plus prior OpenAI baseline),
- verified which providers expose direct cost in response JSON vs token-only usage,
- verified what exists that is equivalent to OpenAI `standard | priority | flex | batch`,
- reviewed Hylla prompt architecture and budget trimming behavior,
- drafted prompt-caching-friendly prompt schema strategy and evaluation plan,
- drafted CI design options for pricing/tier/cache metadata refresh and validation.

## Current Hylla Integration Points

`structured_models.json` is already loaded and enforced in production paths:

- `resources/llm/structured.go:34`
- `resources/llm/structured.go:44`
- `internal/cli/structured_models.go:53`
- `internal/ingest/enrichment/service.go:750`
- `internal/ingest/enrichment/service.go:754`
- `internal/cli/tui/llm_helpers.go:20`

Current enrichment result types do not carry usage/cost fields:

- `internal/core/enrichment.go:37`
- `internal/core/enrichment.go:74`

Current prompt shape puts high-variance data early in templates:

- `resources/prompts/blocks/*.tmpl`
- `internal/ingest/enrichment/service.go:1319`

Prompt budget trimming changes prompt body across runs:

- `internal/ingest/enrichment/service.go:693`
- `internal/ingest/enrichment/service.go:700`

## Provider Comparison (Non-OpenAI) vs OpenAI Tier Concepts

Reference axis:

- `standard`: normal synchronous call
- `priority`: faster/expedited service lane
- `flex`: lower-priority discounted lane
- `batch`: async discounted processing

## Anthropic

Closest mapping:

- `standard`: yes
- `priority`: yes (service tiers doc)
- `flex`: no first-class equivalent documented
- `batch`: yes (Message Batches)

Prompt caching:

- supported
- explicit breakpoint model via `cache_control`
- cache read/write tokens are separated in usage

Cost/accounting notes:

- batch is documented at 50% of standard API pricing
- per-response dollar amount is not the primary billing primitive in normal responses
- org-level usage/cost reporting APIs exist for reconciliation

Key docs:

- https://docs.anthropic.com/en/api/service-tiers
- https://docs.anthropic.com/en/docs/build-with-claude/prompt-caching
- https://docs.anthropic.com/en/docs/build-with-claude/batch-processing
- https://docs.anthropic.com/en/docs/about-claude/pricing
- https://docs.anthropic.com/en/api/admin-api

## OpenRouter

Closest mapping:

- `standard`: yes (default synchronous behavior)
- `priority`: no first-class universal tier enum
- `flex`: no first-class universal tier enum
- `batch`: no first-class universal batch lane exposed like OpenAI/Anthropic

What exists instead:

- provider routing controls (`provider.sort`, fallback policies, constraints)
- prompt caching support for selected upstream providers

Prompt caching:

- supported with provider-specific behavior
- docs list OpenAI, Anthropic, Gemini specifics
- minimum token thresholds differ by upstream provider

Cost/accounting notes:

- response metadata can include direct cost fields (`usage.cost`, cost details)
- generation lookup endpoints expose additional cost details
- this makes OpenRouter the strongest candidate for authoritative per-call response-level cost capture

Key docs:

- https://openrouter.ai/docs/features/provider-routing
- https://openrouter.ai/docs/features/prompt-caching
- https://openrouter.ai/docs/use-cases/usage-accounting
- https://openrouter.ai/docs/api-reference/get-a-generation
- https://openrouter.ai/api/v1/models

## Together.ai

Closest mapping:

- `standard`: yes (normal chat/completions)
- `priority`: partial equivalent in Batch API (`priority` request field), not a general tier enum for all sync calls
- `flex`: no first-class equivalent documented
- `batch`: yes (async batch with completion windows)
- extra mode: `dedicated` endpoint class with different economics/operational behavior

Prompt caching:

- documented support exists
- docs describe prompt caching on Together Inference API for supported Together-hosted models
- dedicated inference docs/changelog indicate caching behavior is effectively on and disable toggles were removed/deprecated

Cost/accounting notes:

- chat responses show usage token counters
- model endpoint docs include pricing metadata
- batch docs describe up to 50% lower cost vs online inference

Key docs:

- https://docs.together.ai/reference/chat-completions-1
- https://docs.together.ai/docs/batch-inference
- https://docs.together.ai/reference/batch-create
- https://docs.together.ai/docs/prompt-caching
- https://docs.together.ai/docs/dedicated-inference
- https://docs.together.ai/changelog/prompt-caching-is-now-default-on-dedicated-endpoints
- https://docs.together.ai/reference/models-1

## Cost Signal Availability by Provider

- Anthropic: usage tokens + cache token split; compute then reconcile.
- OpenRouter: direct response-level cost often available; prefer as authoritative when present.
- Together.ai: usage tokens in response; compute from rate cards and mode; reconcile where possible.

## Required `structured_models.json` Expansion

Keep existing allowlist and add billing metadata sections.

Top-level additions:

- `billing_policy`
- `mode_matrix`
- `usage_field_map`
- `rate_cards`
- `billing_sources`

Model-level additions:

- `supports_modes`
- `supports_service_tiers`
- `supports_prompt_caching`
- `rate_card_ref`

## Example: `mode_matrix` (illustrative)

```json
{
  "mode_matrix": {
    "openai": ["standard", "priority", "flex", "batch"],
    "anthropic": ["standard", "priority", "batch"],
    "openrouter": ["standard"],
    "openai-compat:together": ["standard", "batch", "dedicated"]
  }
}
```

## Cost Calculation Policy

Use provider-reported usage tokens, not local tokenizers, for billing math.

Formula:

- `meter_cost_micro_usd = round(tokens * price_per_token_usd * 1_000_000)`
- `estimated_cost_micro_usd = sum(all meter costs)`

Priority order for cost source:

1. provider response cost fields (if trusted and present)
2. computed from usage + mode/tier rate card
3. reconciled override from billing report APIs

## Prompt Caching Feasibility for Hylla (Current State)

Current issue:

- prompt prefixes are not stable enough for strong cache hit rates because variable fields appear first in templates.

Current dynamic-first fields:

- `ID`
- `Source`
- `Docstring`
- internal context summaries
- external docstrings

Static instructions/schema are currently later in templates.

Implication:

- automatic prefix caching is likely under-utilized today,
- provider-specific advanced caching controls may add complexity without immediate ROI.

## Prompt Restructure Proposal (for caching + quality)

## Design principles

- static, reusable instructions first
- schema and enum constraints in stable canonical order
- examples in stable canonical order
- dynamic repo/block content at the end
- keep semantic behavior unchanged during initial experiment

## Prompt schema variants to maintain in parallel

Variant A (`prompt_schema_v1_baseline`):

- keep existing template layout
- used as control

Variant B (`prompt_schema_v2_cache_first`):

- prefix section: role/rules/enums/examples/schema
- suffix section: node-specific data (`ID`, `Source`, docstrings, context)
- intended to maximize provider prefix reuse

Variant C (`prompt_schema_v3_cache_first_compact`):

- same ordering as v2
- reduced verbosity in repeated instruction text
- compact examples to reduce non-cached token drag

## Provider-specific cache hooks for later phase

- Anthropic: mark stable prefix blocks as cache breakpoints.
- OpenAI/OpenRouter/Together: rely on stable prefix + provider automatic cache behavior where available.

## How to maintain both prompt families for testing

- keep templates versioned by schema ID (for example `resources/prompts/v1/...`, `resources/prompts/v2/...`).
- add `prompt_schema_id` as a runtime selection knob.
- persist `prompt_schema_id` on every usage/cost event.
- include `prompt_schema_id` in digest identity for A/B validity where needed.

## Evaluation Strategy (quality-first, not cheapest-first)

Primary objective:

- best output quality under acceptable latency/cost, not minimum cost.

## Test corpus strategy (repo uncertainty aware)

Use stratified repo set because unknown future repos vary in:

- block kind distribution,
- dependency depth,
- docstring quality,
- project size.

Suggested strata:

- small utility library
- medium service/backend
- large monorepo-like codebase
- sparse-docstring repos
- dense-docstring repos

Use fixed snapshots/commits for reproducibility.

## Online evaluation method

Run A/B/C against same work items and compare:

- structured output success rate
- retries and fallback rate
- summary quality score
- important comment extraction quality
- latency
- effective cost per accepted summary
- cache metrics (eligible tokens, cached tokens, cache hit ratio)

## Quality metrics to track

- `json_valid_rate`
- `schema_conformance_rate`
- `docstring_eval_consistency`
- `important_comment_precision`
- `important_comment_recall`
- `summary_usefulness_score` (human rubric or adjudicator model)

## Cost/efficiency metrics to track

- `cost_per_successful_summary_micro_usd`
- `p50_latency_ms`, `p95_latency_ms`
- `input_tokens`, `output_tokens`, `cached_tokens`
- `cache_hit_ratio`
- `retry_rate`

## Decision rule

Promote new prompt schema only if:

- quality metrics are non-inferior or improved,
- structured reliability is non-inferior,
- latency is acceptable,
- cost is equal or better or justified by quality gain.

## CI Options for Pricing/Tier/Cache Metadata Refresh (Docs-Only Proposal)

This section answers the "draft workflow + schema validation rules" request at the design level (no code yet).

## Option 1: Deterministic Fetcher Pipeline

Design:

- scheduled job fetches provider metadata and docs-derived structured data
- deterministic transformer updates JSON sections
- strict schema and governance validation gates

Pros:

- high repeatability
- easy diff auditing
- low non-determinism

Cons:

- more engineering effort up front
- brittle if provider docs structures change often

Best when:

- you want stable CI behavior and auditable compliance workflow.

## Option 2: Codex-Assisted Evidence Pipeline

Design:

- scheduled job gathers candidate deltas
- Codex validates docs evidence and proposes JSON changes
- policy gate decides auto-merge vs PR

Pros:

- faster adaptation to doc/content structure changes
- lower parser maintenance cost

Cons:

- more non-deterministic behavior
- requires strict guardrails and review policy

Best when:

- docs change frequently and strict parser maintenance is expensive.

## Option 3: Hybrid (Recommended)

Design:

- deterministic ingestion for machine-readable APIs (models/pricing feeds)
- Codex evidence verification only for ambiguous docs-only fields
- strict governance and schema validation before merge

Pros:

- balanced reliability + adaptability
- minimal manual burden for ambiguous updates

Cons:

- two subsystems to maintain

Recommended because:

- Hylla needs high confidence cost metadata,
- provider docs and behavior vary,
- some data is API-native while other data is documentation-only.

## Validation Rules to Enforce in CI

- every `rate_card` must include:
  - `provider_type`, `model_pattern`, `operation`, `mode`, `effective_from`, `source_url`, meter definitions.
- `source_url` must be provider-official domain.
- prices must be non-negative numbers.
- `effective_from` must be valid ISO date.
- `usage_field_map` keys must map to supported normalized meters.
- unknown mode/tier values fail validation.
- stale metadata warning/failure thresholds:
  - warn at 14 days,
  - fail at 30 days (tunable).
- destructive diffs (removals, major price deltas) require PR, no auto-merge.

## Near-Term Recommendation

1. Implement hybrid CI option.
2. Start prompt caching in observation mode only.
3. Launch prompt schema A/B/C evaluation before exposing advanced cache controls to users.
4. Keep quality as primary optimization target; use cost as constraint and comparison axis.

## Sources

Anthropic:

- https://docs.anthropic.com/en/api/service-tiers
- https://docs.anthropic.com/en/docs/build-with-claude/prompt-caching
- https://docs.anthropic.com/en/docs/build-with-claude/batch-processing
- https://docs.anthropic.com/en/docs/about-claude/pricing
- https://docs.anthropic.com/en/api/admin-api

OpenRouter:

- https://openrouter.ai/docs/features/provider-routing
- https://openrouter.ai/docs/features/prompt-caching
- https://openrouter.ai/docs/use-cases/usage-accounting
- https://openrouter.ai/docs/api-reference/get-a-generation
- https://openrouter.ai/api/v1/models

Together.ai:

- https://docs.together.ai/reference/chat-completions-1
- https://docs.together.ai/docs/batch-inference
- https://docs.together.ai/reference/batch-create
- https://docs.together.ai/docs/prompt-caching
- https://docs.together.ai/docs/dedicated-inference
- https://docs.together.ai/changelog/prompt-caching-is-now-default-on-dedicated-endpoints
- https://docs.together.ai/reference/models-1

## Pricing Snapshot JSON (All `structured_models.json` Entries)

Notes:
- JSON does not support comments, so missing/unknown gaps are represented with `status`, `missing_reason`, and `notes` fields.
- Wildcard model ids (`*`) include explicit discovered/documented variant sections where possible.

```json
{
  "pricing_snapshot": {
    "generated_at_utc": "2026-02-07T08:56:30Z",
    "units": "usd_per_1m_tokens",
    "variation_keys": [
      "standard",
      "priority",
      "flex",
      "batch"
    ],
    "source_of_truth_note": "Only provider-published prices or provider API prices are used. When exact values are unavailable or ambiguous, status is missing/conflicting instead of guessed values.",
    "openrouter_models_catalog_snapshot_count": 345,
    "models": [
      {
        "provider_type": "openai",
        "model_id": "gpt-4o",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 1.25,
            "output_per_1m_usd": 10.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 4.25,
            "cached_input_per_1m_usd": 2.125,
            "output_per_1m_usd": 17.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 1.25,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4o",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4o-2024-08-06",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 1.25,
            "output_per_1m_usd": 10.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 4.25,
            "cached_input_per_1m_usd": 2.125,
            "output_per_1m_usd": 17.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o"
          },
          "flex": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-4o",
            "confidence": "family_mapped"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 1.25,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4o",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4o-2024-11-20",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 1.25,
            "output_per_1m_usd": 10.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 4.25,
            "cached_input_per_1m_usd": 2.125,
            "output_per_1m_usd": 17.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o"
          },
          "flex": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-4o",
            "confidence": "family_mapped"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 1.25,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4o",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4o-mini",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": 0.075,
            "output_per_1m_usd": 0.60,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 0.25,
            "cached_input_per_1m_usd": 0.125,
            "output_per_1m_usd": 1.00,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.075,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.30,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4o-mini",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4o-mini-2024-07-18",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": 0.075,
            "output_per_1m_usd": 0.60,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o-mini"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.25,
            "cached_input_per_1m_usd": 0.125,
            "output_per_1m_usd": 1.00,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o-mini"
          },
          "flex": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-4o-mini",
            "confidence": "family_mapped"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.075,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.30,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4o-mini",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4o-mini"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4.1",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 2.0,
            "cached_input_per_1m_usd": 0.5,
            "output_per_1m_usd": 8.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 3.5,
            "cached_input_per_1m_usd": 0.875,
            "output_per_1m_usd": 14.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 1.0,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 4.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4.1",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4.1-2025-04-14",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 2.0,
            "cached_input_per_1m_usd": 0.5,
            "output_per_1m_usd": 8.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 3.5,
            "cached_input_per_1m_usd": 0.875,
            "output_per_1m_usd": 14.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1"
          },
          "flex": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-4.1",
            "confidence": "family_mapped"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 1.0,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 4.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4.1",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4.1-mini",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.4,
            "cached_input_per_1m_usd": 0.1,
            "output_per_1m_usd": 1.6,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 0.7,
            "cached_input_per_1m_usd": 0.175,
            "output_per_1m_usd": 2.8,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.2,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.8,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4.1-mini",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4.1-mini-2025-04-14",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.4,
            "cached_input_per_1m_usd": 0.1,
            "output_per_1m_usd": 1.6,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1-mini"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.7,
            "cached_input_per_1m_usd": 0.175,
            "output_per_1m_usd": 2.8,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1-mini"
          },
          "flex": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-4.1-mini",
            "confidence": "family_mapped"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.2,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.8,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4.1-mini",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1-mini"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4.1-nano",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.1,
            "cached_input_per_1m_usd": 0.025,
            "output_per_1m_usd": 0.4,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 0.2,
            "cached_input_per_1m_usd": 0.05,
            "output_per_1m_usd": 0.8,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.05,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.2,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4.1-nano",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-4.1-nano-2025-04-14",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.1,
            "cached_input_per_1m_usd": 0.025,
            "output_per_1m_usd": 0.4,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1-nano"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.2,
            "cached_input_per_1m_usd": 0.05,
            "output_per_1m_usd": 0.8,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1-nano"
          },
          "flex": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-4.1-nano",
            "confidence": "family_mapped"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.05,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.2,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table does not list cached input for gpt-4.1-nano",
            "confidence": "family_mapped",
            "mapped_from": "gpt-4.1-nano"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 1.25,
            "cached_input_per_1m_usd": 0.125,
            "output_per_1m_usd": 10.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 0.25,
            "output_per_1m_usd": 20.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "direct",
            "input_per_1m_usd": 0.625,
            "cached_input_per_1m_usd": 0.0625,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "direct"
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.625,
            "cached_input_per_1m_usd": 0.0625,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5-2025-08-07",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 1.25,
            "cached_input_per_1m_usd": 0.125,
            "output_per_1m_usd": 10.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 0.25,
            "output_per_1m_usd": 20.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5"
          },
          "flex": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.625,
            "cached_input_per_1m_usd": 0.0625,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.625,
            "cached_input_per_1m_usd": 0.0625,
            "output_per_1m_usd": 5.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5-mini",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.25,
            "cached_input_per_1m_usd": 0.025,
            "output_per_1m_usd": 2.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 0.45,
            "cached_input_per_1m_usd": 0.045,
            "output_per_1m_usd": 3.6,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "direct",
            "input_per_1m_usd": 0.125,
            "cached_input_per_1m_usd": 0.0125,
            "output_per_1m_usd": 1.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "direct"
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.125,
            "cached_input_per_1m_usd": 0.0125,
            "output_per_1m_usd": 1.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5-mini-2025-08-07",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.25,
            "cached_input_per_1m_usd": 0.025,
            "output_per_1m_usd": 2.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-mini"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.45,
            "cached_input_per_1m_usd": 0.045,
            "output_per_1m_usd": 3.6,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-mini"
          },
          "flex": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.125,
            "cached_input_per_1m_usd": 0.0125,
            "output_per_1m_usd": 1.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-mini"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.125,
            "cached_input_per_1m_usd": 0.0125,
            "output_per_1m_usd": 1.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-mini"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5-nano",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.05,
            "cached_input_per_1m_usd": 0.005,
            "output_per_1m_usd": 0.4,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI priority table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "flex": {
            "status": "direct",
            "input_per_1m_usd": 0.025,
            "cached_input_per_1m_usd": 0.0025,
            "output_per_1m_usd": 0.2,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "direct"
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.025,
            "cached_input_per_1m_usd": 0.0025,
            "output_per_1m_usd": 0.2,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5-nano-2025-08-07",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.05,
            "cached_input_per_1m_usd": 0.005,
            "output_per_1m_usd": 0.4,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-nano"
          },
          "priority": {
            "status": "family_mapped",
            "missing_reason": "Not listed in OpenAI priority table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "mapped_from": "gpt-5-nano",
            "confidence": "family_mapped"
          },
          "flex": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.025,
            "cached_input_per_1m_usd": 0.0025,
            "output_per_1m_usd": 0.2,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-nano"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.025,
            "cached_input_per_1m_usd": 0.0025,
            "output_per_1m_usd": 0.2,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5-nano"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5.2",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 1.75,
            "cached_input_per_1m_usd": 0.175,
            "output_per_1m_usd": 14.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 3.5,
            "cached_input_per_1m_usd": 0.35,
            "output_per_1m_usd": 28.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "direct",
            "input_per_1m_usd": 0.875,
            "cached_input_per_1m_usd": 0.0875,
            "output_per_1m_usd": 7.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "direct"
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 0.875,
            "cached_input_per_1m_usd": 0.0875,
            "output_per_1m_usd": 7.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "direct"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5.2-2025-12-11",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "family_mapped",
            "input_per_1m_usd": 1.75,
            "cached_input_per_1m_usd": 0.175,
            "output_per_1m_usd": 14.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5.2"
          },
          "priority": {
            "status": "family_mapped",
            "input_per_1m_usd": 3.5,
            "cached_input_per_1m_usd": 0.35,
            "output_per_1m_usd": 28.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5.2"
          },
          "flex": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.875,
            "cached_input_per_1m_usd": 0.0875,
            "output_per_1m_usd": 7.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI flex table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5.2"
          },
          "batch": {
            "status": "family_mapped",
            "input_per_1m_usd": 0.875,
            "cached_input_per_1m_usd": 0.0875,
            "output_per_1m_usd": 7.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI batch table",
            "confidence": "family_mapped",
            "mapped_from": "gpt-5.2"
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5.2-codex",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 1.75,
            "cached_input_per_1m_usd": 0.175,
            "output_per_1m_usd": 14.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "direct",
            "input_per_1m_usd": 3.5,
            "cached_input_per_1m_usd": 0.35,
            "output_per_1m_usd": 28.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI priority table",
            "confidence": "direct"
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI batch table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          }
        }
      },
      {
        "provider_type": "openai",
        "model_id": "gpt-5.1-codex-mini",
        "mode": "tools",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.25,
            "cached_input_per_1m_usd": 0.025,
            "output_per_1m_usd": 2.0,
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ],
            "notes": "OpenAI standard table",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI priority table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI flex table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "Not listed in OpenAI batch table",
            "source_urls": [
              "https://platform.openai.com/docs/pricing",
              "https://platform.openai.com/docs/models"
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "openai/gpt-4o",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 1.25,
            "output_per_1m_usd": 10,
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ],
            "notes": "From OpenRouter models API pricing fields (prompt/completion/input_cache_read)",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "openai/gpt-4o-2024-08-06",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 1.25,
            "output_per_1m_usd": 10,
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ],
            "notes": "From OpenRouter models API pricing fields (prompt/completion/input_cache_read)",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "openai/gpt-4o-2024-11-20",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 2.5,
            "cached_input_per_1m_usd": 1.25,
            "output_per_1m_usd": 10,
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ],
            "notes": "From OpenRouter models API pricing fields (prompt/completion/input_cache_read)",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "openai/gpt-4o-mini",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": 0.075,
            "output_per_1m_usd": 0.6,
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ],
            "notes": "From OpenRouter models API pricing fields (prompt/completion/input_cache_read)",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "openai/gpt-4o-mini-2024-07-18",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": 0.075,
            "output_per_1m_usd": 0.6,
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ],
            "notes": "From OpenRouter models API pricing fields (prompt/completion/input_cache_read)",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for this model entry",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "google/gemini-*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "missing",
            "missing_reason": "Wildcard pattern requires dynamic lookup; see discovered_variants",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "wildcard_discovered_variants": {
            "matched_count": 13,
            "note": "Matched via prefix google/gemini- from OpenRouter model catalog.",
            "variants": [
              {
                "model_id": "google/gemini-3-flash-preview",
                "standard": {
                  "input_per_1m_usd": 0.5,
                  "output_per_1m_usd": 3,
                  "cached_input_read_per_1m_usd": 0.049999999999999996,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              },
              {
                "model_id": "google/gemini-3-pro-image-preview",
                "standard": {
                  "input_per_1m_usd": 2,
                  "output_per_1m_usd": 12,
                  "cached_input_read_per_1m_usd": 0.19999999999999998,
                  "cached_input_write_per_1m_usd": 0.375
                }
              },
              {
                "model_id": "google/gemini-3-pro-preview",
                "standard": {
                  "input_per_1m_usd": 2,
                  "output_per_1m_usd": 12,
                  "cached_input_read_per_1m_usd": 0.19999999999999998,
                  "cached_input_write_per_1m_usd": 0.375
                }
              },
              {
                "model_id": "google/gemini-2.5-flash-image",
                "standard": {
                  "input_per_1m_usd": 0.3,
                  "output_per_1m_usd": 2.5,
                  "cached_input_read_per_1m_usd": 0.03,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              },
              {
                "model_id": "google/gemini-2.5-flash-preview-09-2025",
                "standard": {
                  "input_per_1m_usd": 0.3,
                  "output_per_1m_usd": 2.5,
                  "cached_input_read_per_1m_usd": 0.03,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              },
              {
                "model_id": "google/gemini-2.5-flash-lite-preview-09-2025",
                "standard": {
                  "input_per_1m_usd": 0.09999999999999999,
                  "output_per_1m_usd": 0.39999999999999997,
                  "cached_input_read_per_1m_usd": 0.01,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              },
              {
                "model_id": "google/gemini-2.5-flash-lite",
                "standard": {
                  "input_per_1m_usd": 0.09999999999999999,
                  "output_per_1m_usd": 0.39999999999999997,
                  "cached_input_read_per_1m_usd": 0.01,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              },
              {
                "model_id": "google/gemini-2.5-flash",
                "standard": {
                  "input_per_1m_usd": 0.3,
                  "output_per_1m_usd": 2.5,
                  "cached_input_read_per_1m_usd": 0.03,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              },
              {
                "model_id": "google/gemini-2.5-pro",
                "standard": {
                  "input_per_1m_usd": 1.25,
                  "output_per_1m_usd": 10,
                  "cached_input_read_per_1m_usd": 0.125,
                  "cached_input_write_per_1m_usd": 0.375
                }
              },
              {
                "model_id": "google/gemini-2.5-pro-preview",
                "standard": {
                  "input_per_1m_usd": 1.25,
                  "output_per_1m_usd": 10,
                  "cached_input_read_per_1m_usd": 0.125,
                  "cached_input_write_per_1m_usd": 0.375
                }
              },
              {
                "model_id": "google/gemini-2.5-pro-preview-05-06",
                "standard": {
                  "input_per_1m_usd": 1.25,
                  "output_per_1m_usd": 10,
                  "cached_input_read_per_1m_usd": 0.125,
                  "cached_input_write_per_1m_usd": 0.375
                }
              },
              {
                "model_id": "google/gemini-2.0-flash-lite-001",
                "standard": {
                  "input_per_1m_usd": 0.075,
                  "output_per_1m_usd": 0.3,
                  "cached_input_read_per_1m_usd": null,
                  "cached_input_write_per_1m_usd": null
                }
              },
              {
                "model_id": "google/gemini-2.0-flash-001",
                "standard": {
                  "input_per_1m_usd": 0.09999999999999999,
                  "output_per_1m_usd": 0.39999999999999997,
                  "cached_input_read_per_1m_usd": 0.024999999999999998,
                  "cached_input_write_per_1m_usd": 0.08333333333333334
                }
              }
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "anthropic/claude-opus-4-1*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "missing",
            "missing_reason": "No exact wildcard match against current OpenRouter ids (hyphen vs dot naming); see candidate_variants",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "wildcard_match_issue": {
            "pattern": "anthropic/claude-opus-4-1*",
            "issue": "Pattern uses '-4-1'/'-4-5' but current OpenRouter ids use dotted forms (e.g., claude-opus-4.1).",
            "candidate_variants": [
              {
                "model_id": "anthropic/claude-opus-4.6",
                "standard": {
                  "input_per_1m_usd": 5,
                  "output_per_1m_usd": 25,
                  "cached_input_read_per_1m_usd": 0.5,
                  "cached_input_write_per_1m_usd": 6.25
                }
              },
              {
                "model_id": "anthropic/claude-opus-4.5",
                "standard": {
                  "input_per_1m_usd": 5,
                  "output_per_1m_usd": 25,
                  "cached_input_read_per_1m_usd": 0.5,
                  "cached_input_write_per_1m_usd": 6.25
                }
              },
              {
                "model_id": "anthropic/claude-sonnet-4.5",
                "standard": {
                  "input_per_1m_usd": 3,
                  "output_per_1m_usd": 15,
                  "cached_input_read_per_1m_usd": 0.3,
                  "cached_input_write_per_1m_usd": 3.75
                }
              },
              {
                "model_id": "anthropic/claude-opus-4.1",
                "standard": {
                  "input_per_1m_usd": 15,
                  "output_per_1m_usd": 75,
                  "cached_input_read_per_1m_usd": 1.5,
                  "cached_input_write_per_1m_usd": 18.75
                }
              },
              {
                "model_id": "anthropic/claude-opus-4",
                "standard": {
                  "input_per_1m_usd": 15,
                  "output_per_1m_usd": 75,
                  "cached_input_read_per_1m_usd": 1.5,
                  "cached_input_write_per_1m_usd": 18.75
                }
              },
              {
                "model_id": "anthropic/claude-sonnet-4",
                "standard": {
                  "input_per_1m_usd": 3,
                  "output_per_1m_usd": 15,
                  "cached_input_read_per_1m_usd": 0.3,
                  "cached_input_write_per_1m_usd": 3.75
                }
              }
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "anthropic/claude-sonnet-4-5*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "missing",
            "missing_reason": "No exact wildcard match against current OpenRouter ids (hyphen vs dot naming); see candidate_variants",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "wildcard_match_issue": {
            "pattern": "anthropic/claude-sonnet-4-5*",
            "issue": "Pattern uses '-4-1'/'-4-5' but current OpenRouter ids use dotted forms (e.g., claude-opus-4.1).",
            "candidate_variants": [
              {
                "model_id": "anthropic/claude-opus-4.6",
                "standard": {
                  "input_per_1m_usd": 5,
                  "output_per_1m_usd": 25,
                  "cached_input_read_per_1m_usd": 0.5,
                  "cached_input_write_per_1m_usd": 6.25
                }
              },
              {
                "model_id": "anthropic/claude-opus-4.5",
                "standard": {
                  "input_per_1m_usd": 5,
                  "output_per_1m_usd": 25,
                  "cached_input_read_per_1m_usd": 0.5,
                  "cached_input_write_per_1m_usd": 6.25
                }
              },
              {
                "model_id": "anthropic/claude-sonnet-4.5",
                "standard": {
                  "input_per_1m_usd": 3,
                  "output_per_1m_usd": 15,
                  "cached_input_read_per_1m_usd": 0.3,
                  "cached_input_write_per_1m_usd": 3.75
                }
              },
              {
                "model_id": "anthropic/claude-opus-4.1",
                "standard": {
                  "input_per_1m_usd": 15,
                  "output_per_1m_usd": 75,
                  "cached_input_read_per_1m_usd": 1.5,
                  "cached_input_write_per_1m_usd": 18.75
                }
              },
              {
                "model_id": "anthropic/claude-opus-4",
                "standard": {
                  "input_per_1m_usd": 15,
                  "output_per_1m_usd": 75,
                  "cached_input_read_per_1m_usd": 1.5,
                  "cached_input_write_per_1m_usd": 18.75
                }
              },
              {
                "model_id": "anthropic/claude-sonnet-4",
                "standard": {
                  "input_per_1m_usd": 3,
                  "output_per_1m_usd": 15,
                  "cached_input_read_per_1m_usd": 0.3,
                  "cached_input_write_per_1m_usd": 3.75
                }
              }
            ]
          }
        }
      },
      {
        "provider_type": "openrouter",
        "model_id": "fireworks/*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "missing",
            "missing_reason": "No fireworks/* matches found in OpenRouter model catalog at snapshot time",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "priority": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal priority tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal flex tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "OpenRouter does not publish a universal batch tier for wildcard entries",
            "source_urls": [
              "https://openrouter.ai/api/v1/models",
              "https://openrouter.ai/docs/features/prompt-caching"
            ]
          },
          "wildcard_discovered_variants": {
            "matched_count": 0,
            "variants": []
          }
        }
      },
      {
        "provider_type": "google",
        "model_id": "gemini-*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "missing",
            "missing_reason": "Wildcard entry spans multiple Gemini models; use documented_variants for current published rates",
            "source_urls": [
              "https://ai.google.dev/pricing"
            ]
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Google Gemini Developer API pricing page does not define a priority tier",
            "source_urls": [
              "https://ai.google.dev/pricing"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Google Gemini Developer API pricing page does not define a flex tier",
            "source_urls": [
              "https://ai.google.dev/pricing"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "Wildcard entry spans multiple Gemini models; use documented_variants for current published batch rates",
            "source_urls": [
              "https://ai.google.dev/pricing"
            ]
          },
          "documented_variants": [
            {
              "model_id": "gemini-3-pro-preview",
              "standard": {
                "input_per_1m_usd": {
                  "<=200k_prompt_tokens": 2.0,
                  ">200k_prompt_tokens": 4.0
                },
                "output_per_1m_usd": {
                  "<=200k_prompt_tokens": 12.0,
                  ">200k_prompt_tokens": 18.0
                },
                "cached_input_per_1m_usd": {
                  "<=200k_prompt_tokens": 0.2,
                  ">200k_prompt_tokens": 0.4
                },
                "cache_storage_per_1m_tokens_per_hour_usd": 4.5
              },
              "batch": {
                "input_per_1m_usd": {
                  "<=200k_prompt_tokens": 1.0,
                  ">200k_prompt_tokens": 2.0
                },
                "output_per_1m_usd": {
                  "<=200k_prompt_tokens": 6.0,
                  ">200k_prompt_tokens": 9.0
                },
                "cached_input_per_1m_usd": {
                  "<=200k_prompt_tokens": 0.2,
                  ">200k_prompt_tokens": 0.4
                },
                "cache_storage_per_1m_tokens_per_hour_usd": 4.5
              }
            },
            {
              "model_id": "gemini-3-flash-preview",
              "standard": {
                "input_per_1m_usd": 0.5,
                "output_per_1m_usd": 3.0,
                "cached_input_per_1m_usd": 0.05,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              },
              "batch": {
                "input_per_1m_usd": 0.25,
                "output_per_1m_usd": 1.5,
                "cached_input_per_1m_usd": 0.05,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              }
            },
            {
              "model_id": "gemini-2.5-pro",
              "standard": {
                "input_per_1m_usd": {
                  "<=200k_prompt_tokens": 1.25,
                  ">200k_prompt_tokens": 2.5
                },
                "output_per_1m_usd": {
                  "<=200k_prompt_tokens": 10.0,
                  ">200k_prompt_tokens": 15.0
                },
                "cached_input_per_1m_usd": {
                  "<=200k_prompt_tokens": 0.125,
                  ">200k_prompt_tokens": 0.25
                },
                "cache_storage_per_1m_tokens_per_hour_usd": 4.5
              },
              "batch": {
                "input_per_1m_usd": {
                  "<=200k_prompt_tokens": 0.625,
                  ">200k_prompt_tokens": 1.25
                },
                "output_per_1m_usd": {
                  "<=200k_prompt_tokens": 5.0,
                  ">200k_prompt_tokens": 7.5
                },
                "cached_input_per_1m_usd": {
                  "<=200k_prompt_tokens": 0.125,
                  ">200k_prompt_tokens": 0.25
                },
                "cache_storage_per_1m_tokens_per_hour_usd": 4.5
              }
            },
            {
              "model_id": "gemini-2.5-flash",
              "standard": {
                "input_per_1m_usd": 0.3,
                "output_per_1m_usd": 2.5,
                "cached_input_per_1m_usd": 0.03,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              },
              "batch": {
                "input_per_1m_usd": 0.15,
                "output_per_1m_usd": 1.25,
                "cached_input_per_1m_usd": 0.03,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              }
            },
            {
              "model_id": "gemini-2.5-flash-lite",
              "standard": {
                "input_per_1m_usd": 0.1,
                "output_per_1m_usd": 0.4,
                "cached_input_per_1m_usd": 0.01,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              },
              "batch": {
                "input_per_1m_usd": 0.05,
                "output_per_1m_usd": 0.2,
                "cached_input_per_1m_usd": 0.01,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              }
            },
            {
              "model_id": "gemini-2.0-flash",
              "standard": {
                "input_per_1m_usd": 0.1,
                "output_per_1m_usd": 0.4,
                "cached_input_per_1m_usd": 0.025,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              },
              "batch": {
                "input_per_1m_usd": 0.05,
                "output_per_1m_usd": 0.2,
                "cached_input_per_1m_usd": 0.025,
                "cache_storage_per_1m_tokens_per_hour_usd": 1.0
              }
            },
            {
              "model_id": "gemini-2.0-flash-lite",
              "standard": {
                "input_per_1m_usd": 0.075,
                "output_per_1m_usd": 0.3,
                "cached_input_per_1m_usd": null,
                "cache_storage_per_1m_tokens_per_hour_usd": null
              },
              "batch": {
                "input_per_1m_usd": 0.0375,
                "output_per_1m_usd": 0.15,
                "cached_input_per_1m_usd": null,
                "cache_storage_per_1m_tokens_per_hour_usd": null
              }
            }
          ]
        }
      },
      {
        "provider_type": "anthropic",
        "model_id": "claude-opus-4-1*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 15.0,
            "cached_input_per_1m_usd": 1.5,
            "output_per_1m_usd": 75.0,
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ],
            "notes": "Base input + cache read + output from Anthropic pricing",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Anthropic priority is service-tier based; public per-token priority multipliers are not listed",
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Anthropic does not publish a flex tier",
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 7.5,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 37.5,
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ],
            "notes": "Anthropic batch table",
            "confidence": "direct"
          },
          "prompt_cache_write_per_1m_usd": {
            "5m": 18.75,
            "1h": 30.0
          },
          "notes": "Wildcard covers Claude Opus 4.1 family; prices shown for Opus 4.1."
        }
      },
      {
        "provider_type": "anthropic",
        "model_id": "claude-sonnet-4-5*",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 3.0,
            "cached_input_per_1m_usd": 0.3,
            "output_per_1m_usd": 15.0,
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ],
            "notes": "Base input + cache read + output from Anthropic pricing",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Anthropic priority is service-tier based; public per-token priority multipliers are not listed",
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Anthropic does not publish a flex tier",
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ]
          },
          "batch": {
            "status": "direct",
            "input_per_1m_usd": 1.5,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 7.5,
            "source_urls": [
              "https://platform.claude.com/docs/en/about-claude/pricing",
              "https://platform.claude.com/docs/en/docs/build-with-claude/prompt-caching",
              "https://platform.claude.com/docs/en/api/service-tiers"
            ],
            "notes": "Anthropic batch table",
            "confidence": "direct"
          },
          "prompt_cache_write_per_1m_usd": {
            "5m": 3.75,
            "1h": 6.0
          },
          "notes": "Wildcard covers Claude Sonnet 4.5 family; prices shown for Sonnet 4.5."
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "openai/gpt-oss-120b",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.60,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.60,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script uses data-batch=0, so batch equals standard for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "openai/gpt-oss-20b",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.05,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.20,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.05,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.20,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script uses data-batch=0, so batch equals standard for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "moonshotai/Kimi-K2-Instruct",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 1.00,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 3.00,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.75,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 2.25,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script applies 25% batch discount for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "moonshotai/Kimi-K2.5",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.50,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 2.80,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.375,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 2.0999999999999996,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script applies 25% batch discount for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "zai-org/GLM-4.5-Air-FP8",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.20,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 1.10,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.1,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.55,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script defaults to 50% batch discount when data-batch is empty",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "Qwen/Qwen3-Next-80B-A3B-Instruct",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 1.50,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 1.50,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script uses data-batch=0, so batch equals standard for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "Qwen/Qwen3-Next-80B-A3B-Thinking",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 1.50,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.15,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 1.50,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script uses data-batch=0, so batch equals standard for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "Qwen/Qwen3-235B-A22B-Thinking-2507",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.65,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 3.00,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.325,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 1.5,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script defaults to 50% batch discount when data-batch is empty",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "Qwen/Qwen3-Coder-480B-A35B-Instruct-FP8",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 2.00,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 2.00,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 2.00,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 2.00,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script uses data-batch=0, so batch equals standard for this model",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "Qwen/Qwen2.5-Coder-32B-Instruct",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.80,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.80,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "Together pricing row marks data-batch=none; batch availability is not explicitly priced for this model",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "meta-llama/Meta-Llama-3.1-8B-Instruct-Turbo",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.18,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.18,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.09,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.09,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script defaults to 50% batch discount when data-batch is empty",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "meta-llama/Meta-Llama-3.1-70B-Instruct-Turbo",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.88,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.88,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.44,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.44,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script defaults to 50% batch discount when data-batch is empty",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "meta-llama/Llama-3.2-3B-Instruct-Turbo",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.06,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.06,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "missing",
            "missing_reason": "Together pricing row marks data-batch=none; batch availability is not explicitly priced for this model",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "meta-llama/Llama-3.3-70B-Instruct-Turbo",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.88,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.88,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.44,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.44,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script defaults to 50% batch discount when data-batch is empty",
            "confidence": "direct_formula"
          }
        }
      },
      {
        "provider_type": "openai-compat",
        "model_id": "meta-llama/Llama-4-Maverick-17B-128E-Instruct-FP8",
        "mode": "json_schema",
        "pricing_variations": {
          "standard": {
            "status": "direct",
            "input_per_1m_usd": 0.27,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.85,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing row",
            "confidence": "direct"
          },
          "priority": {
            "status": "missing",
            "missing_reason": "Together batch endpoint has a request-level priority field, but no universal per-token priority tier table for serverless chat",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "flex": {
            "status": "missing",
            "missing_reason": "Together does not publish a flex tier",
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ]
          },
          "batch": {
            "status": "derived_from_provider_formula",
            "input_per_1m_usd": 0.135,
            "cached_input_per_1m_usd": null,
            "output_per_1m_usd": 0.425,
            "source_urls": [
              "https://www.together.ai/pricing",
              "https://docs.together.ai/docs/batch-inference"
            ],
            "notes": "Together pricing script defaults to 50% batch discount when data-batch is empty",
            "confidence": "direct_formula"
          }
        }
      }
    ]
  }
}
```
