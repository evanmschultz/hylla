# Stream F — LLM API Library Evaluation for hylla-next

**Author**: go-research-agent (Sonnet via Opus orch direction)
**Date**: 2026-05-14
**Scope**: research-only — informs future build drops; OUT OF SCOPE for DROP_5.3 SPEC text.
**Status**: completed with explicit budget exhaustion + Unknowns routed.

---

## Tool-budget posture (read first)

This research was executed under a constrained tool budget AND a partial-permission environment:

- **Context7**: 3 `resolve-library-id` + 3 `query-docs` calls executed (within budget).
- **WebSearch / WebFetch**: **DENIED at environment level on every attempt**. Two WebSearch calls and one WebFetch call returned "Permission to use ... has been denied." Every "live-internet" axis (last-commit date, star count, recent issue trackers, license-file-content-verification, GitHub README content) is therefore **unverifiable in-session** and routed to §7 UNKNOWNS.
- **Hylla MCP**: free; used for current Hylla fantasy usage + go.mod pin verification.
- **`bash find` outside polyglot-foundation working dir**: DENIED. Fantasy module-cache inspection blocked; cannot read the fork's source locally.
- **`bash grep` on workflow/drops dir**: DENIED. Prior-stream cross-reference for LLM-lib mentions done via Read of `FILE_UPDATE_TRACKER.md` only.

**Consequence**: this deliverable carries a **larger Unknowns surface than Streams A-E** (which all had WebFetch unrestricted). Several axes documented from Context7 evidence are **structurally trustworthy** (Context7 = vendor-published doc indexing) but **freshness/maintenance/license axes are not in-session-verifiable**. Dev decides whether to dispatch a follow-up live-internet pass before adopting any recommendation.

---

## §1 — Goal

Restate dev's directive verbatim (paraphrased from orch spawn prompt):

> "find a better option for polyglot api that includes embeddings instead of using my fantasy fork? have a subagent research online and context7! we want to use one package that allows all openai compat APIs for summary AND embeddings!"

Decomposed requirements:

1. **R1 — Polyglot API surface**. Single Go library that targets the OpenAI-compatible REST contract via configurable base URL → reaches OpenAI, Ollama (local), Groq, Together, OpenRouter, vLLM, LM Studio, Anthropic-via-OpenAI-shim, etc. without code change per provider.
2. **R2 — Summary / chat completion**. Used for concept extraction + enrichment summarization. Streaming and structured-output (JSON schema) both required (current fantasy adapter uses both — Hylla evidence below).
3. **R3 — Embeddings on the SAME library**. Vector search depends on it. The 50-50 split fantasy currently uses (`Provider` + `EmbeddingProvider` from same module) is the bar — switching to a chat-only library AND a separate embeddings library is a regression.
4. **R4 — Active maintenance**. UNVERIFIABLE in-session (WebSearch/WebFetch denied); routed to UNKNOWNS.
5. **R5 — License compatibility** (Apache-2.0 / MIT / BSD). UNVERIFIABLE in-session for libraries not pinned in current Hylla's go.sum. Routed to UNKNOWNS.
6. **R6 — Go-idiomatic**. `context.Context` cancellation, no global state, errgroup-friendly, pure Go (no cgo).

**Implicit R7 (from current fantasy adapter shape)**: streaming with delta callbacks, usage telemetry, provider-cost telemetry (Hylla evidence: `applyOpenRouterProviderCost` private func), schema-from-Go-struct → JSON schema → structured-output round-trip with repair-fallback when validation fails.

---

## §2 — Current Hylla fantasy usage

### §2.1 — Module identity

Source: Hylla MCP `hylla_node_full` on `github.com/evanmschultz/hylla/internal/adapters/enrich/fantasy` (snapshot 9; latest commit `92a2445d`).

Verbatim from `deps_package_versions`:

```json
{
  "charm.land/fantasy": "v0.0.0-20260219222711-d1be5103494b",
  "charm.land/fantasy/providers/openrouter": "v0.0.0-20260219222711-d1be5103494b",
  "charm.land/fantasy/schema": "v0.0.0-20260219222711-d1be5103494b"
}
```

**Naming clarification**: dev called this "fantasy fork" in the spawn prompt. The current Hylla `internal/adapters/enrich/fantasy/` package depends on `charm.land/fantasy` — Charm publishes the canonical module under the **`charm.land/fantasy`** import path (not `github.com/charmbracelet/fantasy`). The repository is hosted at `github.com/charmbracelet/fantasy` but `charm.land/fantasy` is the canonical module path. Dev's "fantasy fork" most likely refers to a personal fork of that GitHub repo with private patches; **the fork's exact provenance and delta vs upstream is NOT verifiable in-session** (WebFetch denied; module cache outside permitted bash scope). Routed to §7 UNKNOWNS.

**Version pin**: `v0.0.0-20260219222711-d1be5103494b` — pseudo-version means current Hylla pulls fantasy from a specific commit (`d1be5103494b`) on 2026-02-19. This is consistent with "still being iterated upstream and not yet tagged."

### §2.2 — Surface in use

Source: Hylla `hylla_node_full` `contains_ids` + per-method `summary` fields on the fantasy adapter package.

Adapter surface (`internal/adapters/enrich/fantasy/client.go`):

| Symbol | Role |
|---|---|
| `Client` (struct) | wraps `fantasy.Provider` + optional `fantasyai.EmbeddingProvider` + `ProviderOptions` + `providerType` string |
| `NewClient(provider, opts, providerType)` | constructor; type-asserts provider to `fantasyai.EmbeddingProvider` for embedding capability |
| `Client.Summarize` | plain-text OR structured-object generation; uses `Generate` (text) / `GenerateObject` (schema); `fallbackStructuredSummary` on validation error |
| `Client.SummarizeStream` | streaming summarization; forwards text deltas + meta-deltas (tool events, reasoning) to `onDelta` callback; collects usage + provider-cost telemetry on finish |
| `Client.Embed` | embeddings via `model.Embed` with `EmbeddingCall` + provider options + dimensions; returns `[][]float32` + telemetry |
| `applyOpenRouterProviderCost` (private) | OpenRouter-specific cost-telemetry extraction; depends on `charm.land/fantasy/providers/openrouter` sub-package |
| `schemaFromAny` / `schemaFromMap` / `schemaFromStructuredOutput` | convert Hylla's schema descriptors → fantasy `schema.*` types |
| `extractRepairText` / `salvageObjectFailure` / `normalizeJSONPayload` / `shouldFallbackStructuredProviderError` | structured-output repair pipeline — handles partial / malformed object generation |
| `usageTotalsFromFantasy` | normalize fantasy `Usage` → Hylla `core.UsageTotals` |

### §2.3 — Fantasy capabilities the adapter EXERCISES

Empirically (from Hylla summaries):

1. **Chat completion (text generation)** — `Generate`.
2. **Structured output with schema** — `GenerateObject` + `fantasy/schema` sub-package.
3. **Streaming** — delta callbacks for text + meta (reasoning, tool events).
4. **Embeddings** — same `Provider` exposes `EmbeddingProvider` via type assertion; `model.Embed` + `EmbeddingCall` with dimensions parameter.
5. **Usage telemetry** — token counts.
6. **Provider-cost telemetry** — OpenRouter-specific cost-per-call via dedicated sub-package.
7. **Provider options + URL/header overrides** — per `ProviderConfig` struct in `internal/core/config.go` (`docstring`: "selects a driver and provider type, supplies credentials (API key env variable, organization/project), allows URL/header overrides, switches on features like Responses API and skipping auth, and carries provider-specific options and regional settings for platforms such as Azure, Google/Vertex, and Anthropic").

### §2.4 — Provider footprint in current Hylla

`charm.land/fantasy/providers/openrouter` is the **only** fantasy provider sub-package imported. The `ProviderConfig` docstring references "Azure, Google/Vertex, and Anthropic" — fantasy likely supports those upstream, but current Hylla's adapter uses provider IDs to switch driver behavior, not separate fantasy sub-package imports. **Whether fantasy upstream has matching providers for every target (Azure/Google/Vertex/Anthropic) is NOT in-session-verifiable** (WebFetch denied) — routed to UNKNOWNS.

### §2.5 — Integration shape conclusion

Current Hylla treats fantasy as a **rich SDK** — not just a thin OpenAI HTTP client. The adapter relies on:

- Schema reflection (`fantasy/schema`) — Hylla doesn't carry its own JSON-schema reflector.
- Structured-output repair fallback — fantasy supports `GenerateObject` semantics with validation-error-based retry.
- Streaming-with-meta-deltas (reasoning, tool events) — fantasy publishes more than plain text-deltas.
- Provider-specific cost extraction (OpenRouter) — fantasy exposes provider-native cost fields.
- Embedding-on-same-Provider via type assertion — single configuration object reaches both chat + embeddings.

**The "gap motivating change"** is not visible from current Hylla code — there is no `// TODO: replace fantasy` comment surfaced by Hylla search. Dev's stated motivation in the spawn prompt is the spawn-prompt itself: "find a better option than my fork." Whether the fork-maintenance burden is the gap, or whether fantasy upstream has stalled, or whether a different library has materially better OpenAI-compat coverage — these are dev's judgment calls, not facts visible from code.

---

## §3 — Candidate matrix

Six candidates evaluated against axes (a)-(j). **Cells marked "UNVERIFIABLE"** failed to resolve in-session due to WebSearch/WebFetch denial. **Cells marked "Context7 confirmed"** are verbatim-quoted from Context7 query-docs results below.

### §3.1 — Candidates considered

| # | Module | Why on the list |
|---|---|---|
| C1 | `charm.land/fantasy` (upstream, not the fork) | Incumbent reference; dev's fork derives from this |
| C2 | `github.com/openai/openai-go` (v3) | Official OpenAI SDK; widely used; OpenAI-compat is its native domain |
| C3 | `github.com/sashabaranov/go-openai` | De-facto unofficial Go OpenAI client; pre-dates official SDK |
| C4 | `github.com/tmc/langchaingo` | LangChain Go port; framework-style; multi-provider |
| C5 | `github.com/cloudwego/eino` | Bytedance Go LLM framework |
| C6 | `github.com/firebase/genkit` (Go) | Google's Genkit Go runtime |

### §3.2 — Per-candidate evaluation

#### C1 — `charm.land/fantasy` (upstream)

| Axis | Finding | Source |
|---|---|---|
| (a) OpenAI-compat + embeddings on same lib | YES (in use today by Hylla). Provider abstraction wraps multiple providers including OpenRouter; embeddings via `fantasyai.EmbeddingProvider` type assertion on same Provider. | Hylla `NewClient` summary + `deps_package` |
| (b) Chat ergonomics | Provider-abstracted; `Generate` for text, `GenerateObject` for structured; uses Provider Options pattern | Hylla `Client.Summarize` summary |
| (c) Embeddings | YES — `EmbeddingCall` with dimensions; `model.Embed` returns vectors | Hylla `Client.Embed` summary |
| (d) Maintenance | Pseudo-version pinned at 2026-02-19 commit `d1be5103494b`. Active recently. **Beyond Feb 2026 status UNVERIFIABLE in-session.** | Hylla go.mod pin |
| (e) License | UNVERIFIABLE in-session (WebFetch denied). Charm projects historically MIT or Apache-2.0; *not in-session-verified*. | UNKNOWN |
| (f) Deps | UNVERIFIABLE precisely; transitively pulls `charm.land/fantasy/schema` + per-provider sub-packages. Pure Go expected (Charm convention). | Inferred only |
| (g) Streaming | YES with meta-deltas (reasoning, tool events) | Hylla `Client.SummarizeStream` summary |
| (h) Tool / function calling | Implied YES (stream forwards `tool events` meta) — but not directly exercised by current adapter | Hylla `formatSummaryStreamMeta` reference |
| (i) Concurrency | Context-cancellable (adapter wraps with `withTimeout`); no evidence of global state | Hylla `withTimeout` + `Client` struct |
| (j) vs incumbent | IS the incumbent | — |

**Strengths**: full feature surface already proven in Hylla; structured-output repair pipeline; provider-cost telemetry on OpenRouter; streaming meta-deltas including reasoning.

**Weaknesses**: pre-1.0 pseudo-version pin (`v0.0.0-...`) implies pre-stable API; dev maintains a personal fork (fork-maintenance cost); upstream maintenance status UNVERIFIABLE in-session.

#### C2 — `github.com/openai/openai-go` (v3)

Source: Context7 `/openai/openai-go` query-docs.

| Axis | Finding | Source |
|---|---|---|
| (a) OpenAI-compat + embeddings on same lib | Chat + embeddings live on same client (`client.Chat.Completions.New` + `client.Embeddings.New`). Custom base URL is via `option.WithBaseURL` per official SDK convention. **Direct Context7 example for `option.WithBaseURL` not retrieved in budget** — only Azure-specific `azure.WithEndpoint` confirmed. *Best practice: official OpenAI SDK ships generic `option.WithBaseURL` per langchaingo's openrouter example below which uses an analogous pattern; UNVERIFIED in-session for openai-go v3 specifically.* Routed to UNKNOWNS. | Context7 verbatim quote (see below) |
| (b) Chat ergonomics | `client.Chat.Completions.New(ctx, openai.ChatCompletionNewParams{...})`. Strong typing; `openai.UserMessage`, `openai.DeveloperMessage` helpers. Seed parameter exposed. | Context7 verbatim |
| (c) Embeddings | YES — `client.Embeddings.New(ctx, openai.EmbeddingNewParams{Input: ..., Model: openai.EmbeddingModelTextEmbedding3Small})`; returns `*CreateEmbeddingResponse` with `Data[i].Embedding` + `Usage`. | Context7 verbatim |
| (d) Maintenance | Repo is official OpenAI; current major version is **v3** (Context7 imports `github.com/openai/openai-go/v3`). Implies recent major-version bump. **Last-commit date / release cadence UNVERIFIABLE in-session.** | Context7 import path |
| (e) License | UNVERIFIABLE in-session. Official OpenAI SDKs are historically Apache-2.0; *not in-session-verified*. | UNKNOWN |
| (f) Deps | Pure Go (Context7 examples import nothing CGO-flagged); pulls `auth` + `option` sub-packages from the v3 module; uses `github.com/invopop/jsonschema` in examples for schema reflection (consumer-side, not SDK-mandated). | Context7 example imports |
| (g) Streaming | YES — `client.Chat.Completions.NewStreaming(ctx, params)` returns iterator with `stream.Next()` / `stream.Current()` / `stream.Err()`. | Context7 verbatim |
| (h) Tool / function calling | YES — `ChatCompletionFunctionTool` + `FunctionDefinitionParam` with name/description/parameters; tool calls in `completion.Choices[0].Message.ToolCalls`. | Context7 verbatim |
| (i) Concurrency | `ctx context.Context` parameter on every call; `option.WithRequestTimeout` for per-retry timeouts; `ctx.WithTimeout` for overall lifecycle. No global state in examples. | Context7 verbatim |
| (j) vs fantasy | More-narrow surface than fantasy (no built-in multi-provider abstraction; consumer must wire base-URL + auth per provider). Stronger when used as a thin OpenAI-compat HTTP client. | Comparison |

**Verbatim Context7 quotes** (selected):

> Embeddings: `client.Embeddings.New(ctx context.Context, body openai.EmbeddingNewParams) (*openai.CreateEmbeddingResponse, error)`

> Streaming chat: `stream := client.Chat.Completions.NewStreaming(ctx, openai.ChatCompletionNewParams{...})`; iterated via `for stream.Next() { evt := stream.Current(); ... }`.

> Tool calls: `Tools: []openai.ChatCompletionToolUnionParam{ openai.ChatCompletionFunctionTool(openai.FunctionDefinitionParam{Name: "get_weather", ...}) }`; round-trip via `params.Messages = append(params.Messages, completion.Choices[0].Message.ToParam())`.

> Structured output: `ResponseFormat: openai.ChatCompletionNewParamsResponseFormatUnion{ OfJSONSchema: &openai.ResponseFormatJSONSchemaParam{ JSONSchema: openai.ResponseFormatJSONSchemaJSONSchemaParam{ Name: "...", Schema: SchemaVar, Strict: openai.Bool(true) } } }`.

**Strengths**: official; v3 implies recent major iteration; full chat + embeddings + streaming + tool calls + structured output; idiomatic `ctx`-first; strong typing with union parameter shapes; Azure variant for Azure OpenAI.

**Weaknesses**: NO multi-provider abstraction layer baked in — consumer must wire base-URL + custom auth header per non-OpenAI provider; NO structured-output repair fallback (fantasy's feature); NO built-in cost-telemetry for non-OpenAI providers like OpenRouter. Consumer carries that complexity.

#### C3 — `github.com/sashabaranov/go-openai`

Source: Context7 `resolve-library-id` only; **no query-docs spent** (budget exhausted on openai-go + langchaingo). Description from Context7 search:

> "Go OpenAI is an unofficial Go client library for the OpenAI API, providing support for ChatGPT, GPT-3, GPT-4, DALL·E, and Whisper models."

| Axis | Finding | Source |
|---|---|---|
| (a) OpenAI-compat + embeddings on same lib | Library publishes `ClientConfig` with `BaseURL` field; consumer overrides for Ollama/Groq/etc. is community-documented pattern. **Not in-session-verified.** | Context7 description only |
| (b) Chat | YES (project predates official SDK; widely used) | Context7 description |
| (c) Embeddings | YES (mentioned via "DALL·E, Whisper models" implying broader API coverage); explicit embeddings endpoint not in-session-verified. | Inferred |
| (d) Maintenance | UNVERIFIABLE in-session | UNKNOWN |
| (e) License | UNVERIFIABLE in-session (historically Apache-2.0) | UNKNOWN |
| (f) Deps | Pure Go (Context7 reputation = high, snippets = 87) | Inferred |
| (g) Streaming | YES (long-standing feature) | UNVERIFIED |
| (h) Tool / function calling | YES (community-extensive coverage) | UNVERIFIED |
| (i) Concurrency | `ctx`-first per Go-idiom expectation | UNVERIFIED |
| (j) vs fantasy | Lower-level than fantasy; thin HTTP wrapper; no multi-provider abstraction beyond `BaseURL` swap | Comparison |

**Strengths**: massive community usage; pre-dates official SDK; stable API (no major version churn in recent memory).

**Weaknesses**: unofficial — risk of falling behind OpenAI API additions vs official `openai-go` v3; same multi-provider gap as C2 (consumer wires per-provider).

**Note**: this candidate **could not be deeply verified in-session** due to query-docs budget exhaustion. The dev's deeper investigation here is needed before adoption.

#### C4 — `github.com/tmc/langchaingo`

Source: Context7 `/tmc/langchaingo` query-docs.

| Axis | Finding | Source |
|---|---|---|
| (a) OpenAI-compat + embeddings on same lib | **YES — explicitly designed for this.** Verbatim Context7 example: `openai.New(openai.WithModel(...), openai.WithBaseURL("https://openrouter.ai/api/v1"), openai.WithToken(apiKey))`. Plus `embeddings.NewEmbedder(llm)` reuses the same LLM client. | Context7 verbatim |
| (b) Chat ergonomics | `llm.GenerateContent(ctx, messages, llms.WithJSONMode())` — `messages` are `[]llms.MessageContent` built with `llms.TextParts(llms.ChatMessageTypeSystem, "...")`. | Context7 verbatim |
| (c) Embeddings | **YES — same client.** `embedder, _ := embeddings.NewEmbedder(llm)`; then `embedder.EmbedQuery(ctx, text)` for single + `embedder.EmbedDocuments(ctx, docs)` for batch (auto-batched). | Context7 verbatim |
| (d) Maintenance | Context7 reputation = High; benchmark score 80.9; 988 snippets indexed. Implies broad doc surface. **Last commit / release cadence UNVERIFIABLE in-session.** | Context7 metadata |
| (e) License | UNVERIFIABLE in-session (historically MIT per LangChain norms). | UNKNOWN |
| (f) Deps | Framework-style — pulls in vector stores, agents, memory if used. Selective imports (`llms/openai`, `embeddings`) are tree-shaken — consumer pays for what they use. | Context7 imports |
| (g) Streaming | YES — `llms.WithStreamingFunc(...)` option (community-documented); not directly in retrieved Context7 snippets but implied by framework design. | UNVERIFIED in snippets |
| (h) Tool / function calling | YES via `llms.WithTools(...)` option family. | UNVERIFIED in retrieved snippets |
| (i) Concurrency | `ctx` first on every example. | Context7 verbatim |
| (j) vs fantasy | langchaingo is a **framework** (LangChain-port semantics) — agents, chains, memory, vector stores live alongside LLM clients. fantasy is a **focused SDK** for LLM provider abstraction. Framework cost: more concepts to learn; framework win: vector store + retriever ecosystem if Hylla wants those later. | Comparison |

**Verbatim Context7 quote** (the critical one):

> ```go
> llm, err := openai.New(
>     openai.WithModel("meta-llama/llama-3.2-3b-instruct:free"),
>     openai.WithBaseURL("https://openrouter.ai/api/v1"),
>     openai.WithToken(apiKey),
> )
> ```
> "OpenRouter uses an OpenAI-compatible API. This means you can use the OpenAI client with a custom base URL to interact with OpenRouter."

This is the canonical "swap-providers-by-base-URL" pattern in Go. langchaingo explicitly endorses it.

> JSON-mode example README: "This example supports multiple AI backends including OpenAI, Ollama, Anthropic, and Google AI."

**Strengths**: explicit multi-provider design; chat + embeddings on same client; broad ecosystem (vector stores, agents, retrievers); JSON-mode + tool calls; framework abstraction shields code from per-provider quirks; benchmark score 80.9 (Context7 quality signal).

**Weaknesses**: framework size — pulls in more concepts than a thin SDK; structured-output via `WithJSONMode()` is JSON-mode (model returns JSON string parsed by consumer) — **NOT the same as openai-go v3's strict-schema-enforced structured output**. Repair-fallback semantics fantasy has are NOT present. JSON-schema strict-mode (200-char-string-enum-validation guaranteed by API) is not in retrieved snippets — likely possible via raw openai-go behind langchaingo's `WithResponseFormat`, but UNVERIFIED.

#### C5 — `github.com/cloudwego/eino`

Source: Context7 `resolve-library-id` only; **no query-docs spent** (budget exhausted).

> "Eino is a Golang framework for building LLM applications, offering reusable components, a composition framework for managing complexity, and tools for the entire development lifecycle." (Context7 description, reputation = High, score 72)

| Axis | Finding | Source |
|---|---|---|
| (a) OpenAI-compat + embeddings on same lib | Component-architecture implies yes via `eino-ext` providers; **not in-session-verified.** | Description only |
| (b)-(j) | UNVERIFIED in-session | UNKNOWN |

**Note**: eino is Bytedance-maintained, framework-style like langchaingo, with separate `eino-ext` repo for component implementations. Strong Chinese-language doc presence (per multiple `websites/cloudwego_cn_eino` Context7 entries). **Adoption risk**: framework lock-in; learning curve; doc-language friction if dev doesn't read Chinese. Dev should evaluate against langchaingo if framework approach is acceptable.

#### C6 — `github.com/firebase/genkit` (Go)

**NOT investigated via Context7** (resolve-library-id budget exhausted on openai-go / langchaingo / eino). From orch's prior knowledge surface: Genkit is Google's framework with Go runtime; provider plugins exist but OpenAI-compat-base-URL story is **UNKNOWN in-session.**

**Note**: any orch-side knowledge here pre-dates the 2026 cutoff and is not freshness-verified. Genkit-Go is recommended for follow-up only if dev wants to widen the candidate net.

### §3.3 — Matrix summary

| | C1 fantasy | C2 openai-go v3 | C3 sashabaranov | C4 langchaingo | C5 eino | C6 genkit-go |
|---|---|---|---|---|---|---|
| (a) OpenAI-compat + embed | **incumbent, works** | thin SDK; base-URL UNVERIFIED in snippets | base-URL via ClientConfig (UNVERIFIED) | **explicit multi-provider** | UNVERIFIED | UNVERIFIED |
| (b) Chat | yes | yes | yes (inferred) | yes | UNVERIFIED | UNVERIFIED |
| (c) Embeddings | yes (type assert) | yes (`Embeddings.New`) | yes (inferred) | yes (`NewEmbedder(llm)`) | UNVERIFIED | UNVERIFIED |
| (d) Maintenance | UNVERIFIED | UNVERIFIED (v3 = recent) | UNVERIFIED | UNVERIFIED | UNVERIFIED | UNVERIFIED |
| (e) License | UNVERIFIED | UNVERIFIED | UNVERIFIED | UNVERIFIED | UNVERIFIED | UNVERIFIED |
| (f) Deps | pure Go (Charm) | pure Go | pure Go | framework | framework | framework |
| (g) Streaming | yes (+meta) | yes | yes (UNVERIFIED) | yes (UNVERIFIED) | UNVERIFIED | UNVERIFIED |
| (h) Tools | yes (+meta) | yes | yes (UNVERIFIED) | yes (UNVERIFIED) | UNVERIFIED | UNVERIFIED |
| (i) Concurrency | yes | yes | yes (Go-idiom) | yes | UNVERIFIED | UNVERIFIED |
| (j) vs fantasy | self | thinner | thinner | framework | framework | framework |

---

## §4 — Fantasy comparison

### §4.1 — What fantasy does that alternatives may not

1. **Structured-output repair pipeline**. `Client.Summarize` falls back via `fallbackStructuredSummary` when `GenerateObject` fails; `extractRepairText` + `salvageObjectFailure` + `normalizeJSONPayload` handle partial / malformed output recovery. **No retrieved Context7 snippet for openai-go or langchaingo shows equivalent built-in repair semantics.** Consumer must build this themselves on top of any C2/C3/C4.
2. **Streaming with meta-deltas including reasoning + tool events**. fantasy `SummarizeStream` forwards `reasoning` deltas + `tool events` via `formatSummaryStreamMeta`. openai-go v3 surfaces reasoning via `Delta.Content` + tool-call accumulation but **the unified meta-stream-callback shape (single onDelta with typed meta payloads) is a fantasy convenience.** langchaingo `WithStreamingFunc` takes raw bytes — consumer parses.
3. **Provider-native cost telemetry (OpenRouter)**. `applyOpenRouterProviderCost` extracts OpenRouter's per-call cost from response payload. openai-go v3 reports OpenAI `Usage` (tokens, not USD); langchaingo reports usage same. OpenRouter-style provider cost requires per-provider parsing the consumer writes.
4. **Provider abstraction with Provider Options**. `Provider` interface + `ProviderOptions` lets the adapter switch between OpenAI / Anthropic / Google / Vertex / Azure / OpenRouter at the **library** layer, not the consumer layer. langchaingo has analog (`llms/openai`, `llms/anthropic`, etc.) but **each provider is a separate Go package** — consumer maintains the dispatch.
5. **Schema reflection**. `charm.land/fantasy/schema` provides JSON-schema-from-Go-type. openai-go v3 examples use `github.com/invopop/jsonschema` (third-party); langchaingo uses raw `json.RawMessage` for schema. fantasy bundles this.

### §4.2 — What alternatives do that fantasy may not

1. **Maturity / community size** (UNVERIFIABLE in-session). openai-go v3 is official-Google-of-OpenAI-SDKs equivalent; langchaingo has 988 Context7 snippets indexed; fantasy is pre-1.0 pseudo-versioned. Conventional wisdom says official > community framework > pre-1.0 boutique.
2. **Embeddings batching ergonomics**. langchaingo `embedder.EmbedDocuments(ctx, docs)` auto-batches per provider rate limits. fantasy `Client.Embed` builds an `EmbeddingCall` per call — **batching behavior UNVERIFIED in-session** (not visible in Hylla summary).
3. **Strict JSON-schema mode** (openai-go v3 specific). C2's `Strict: openai.Bool(true)` enables OpenAI's strict-schema validation — model returns JSON conforming to schema or refuses. fantasy `GenerateObject` does its own validate-then-repair loop. Strict-mode at API level is **faster and more reliable** when supported.
4. **Vector-store + retriever ecosystem** (langchaingo). C4 ships pgvector, pinecone, chroma, weaviate integrations. fantasy is LLM-only. Hylla uses DGraph natively → langchaingo's vector stores are NOT a gain for Hylla today.
5. **No personal-fork maintenance burden** (any of C2-C5 vs C1-fork). The strongest argument FOR switching: dev maintains a fork of fantasy. C2 (official OpenAI SDK) eliminates fork maintenance entirely.

### §4.3 — Fork-vs-upstream-fantasy is a separate question

Dev's spawn-prompt framing was "fantasy fork" → "find a better option than the fork." Two separable questions:

1. **Switch from fork → upstream fantasy.** If the fork's delta is minor (rebase-debt + a feature or two), moving back to upstream `charm.land/fantasy` is the *cheapest* migration — same surface, no fork burden. **The fork's actual delta is NOT in-session-verifiable** (WebFetch denied; module cache outside permitted bash scope). Routed to UNKNOWNS.
2. **Switch from fantasy (fork or upstream) → other library.** Materially-better-option question. This is what §3 evaluates.

**Both questions should be answered in sequence**: first inspect the fork's delta with dev (or a follow-up live-internet pass) → if delta is trivial, return to upstream and stop; if delta is structural, then evaluate the §3 alternatives properly.

---

## §5 — Recommendation

### §5.1 — Headline: NOT enough in-session evidence to recommend a switch confidently

Three layers of UNKNOWNS make a strong recommendation reckless:

- License axis (e) UNVERIFIED for every candidate.
- Maintenance axis (d) UNVERIFIED for every candidate.
- Fork-vs-upstream-fantasy delta UNVERIFIED.

The dev directive **"find a better option"** is answerable only with: "here are the candidates that *might* be better; here is what each does provably-well; here is what cannot be verified in-session; dev decides with one live-internet pass."

### §5.2 — Conditional recommendations (dev picks based on which UNKNOWNS resolve)

**Scenario A — fork delta is trivial, upstream fantasy still maintained, fantasy works**

Recommendation: **return to upstream `charm.land/fantasy`**. Cheapest path. Keep current adapter; drop fork. Zero migration cost beyond `go.mod` replace-directive removal.

**Scenario B — fork delta is structural OR fantasy upstream stalls**

Two viable replacement paths:

- **B1 — `github.com/openai/openai-go` v3** (official; thin SDK). Strongest when: Hylla wants direct OpenAI-API-shape, low surface area, minimal abstractions. Consumer (Hylla) keeps the existing `internal/adapters/enrich/` port shape, writes one adapter per provider (`adapters/enrich/openai_compat/`) using `option.WithBaseURL` (UNVERIFIED but expected pattern), handles provider-specific telemetry (cost, etc.) in adapter. **Adds work**: schema reflection (use `invopop/jsonschema`), repair pipeline (re-implement fantasy's salvage logic), tool-call round-trip wiring, streaming-meta typed envelope.
- **B2 — `github.com/tmc/langchaingo`** (framework; explicit multi-provider). Strongest when: Hylla wants to ride the LangChain ecosystem long-term, accepts framework concepts, values batched-embeddings + provider-swap-by-base-URL as core abstractions. **Adds work**: structured-output strictness (langchaingo's WithJSONMode is JSON-mode not strict-schema; may need to drop to raw openai sub-pkg for strict), repair pipeline (same as B1 — re-implement), provider-cost telemetry for OpenRouter (re-implement).

**Neither B1 nor B2 trivially replaces fantasy's repair + cost + meta-stream features**. They both shift implementation complexity from "fantasy maintains it for me" → "Hylla maintains it in adapter layer." The trade-off is:

- B1 has **smaller library surface**, more **standard** behavior, less **framework lock-in**.
- B2 has **broader feature surface** (vector stores, agents) Hylla does not currently need.
- C1 (status quo upstream fantasy) has **the highest feature density per LOC** in the adapter and **the highest novelty / pre-1.0 risk**.

### §5.3 — Default recommendation under uncertainty

**Status-quo-bias**: until dev resolves the UNKNOWNS, **stay on fantasy (preferably upstream, not fork)** and route the deeper evaluation to a follow-up Stream F.2 with live-internet permission.

The "fork-maintenance burden" complaint is real but solvable by returning to upstream first (Scenario A). Library replacement is a DROP_6+ concern, NOT a DROP_5.3 blocker.

### §5.4 — Hybrid is NOT recommended

The spawn-prompt requirement is "**one package** that allows all openai-compat APIs for summary AND embeddings." Splitting chat (e.g. openai-go v3) from embeddings (e.g. langchaingo embedder) violates that constraint and adds a second dependency edge. Every viable candidate (C1, C2, C3, C4, C5) ships chat + embeddings on the same module — no hybrid is needed.

---

## §6 — Migration cost

### §6.1 — If KEEPING fantasy (Scenario A or §5.3 default)

**Ongoing fork-maintenance cost** (Scenario A) — return to upstream:

- Audit fork delta (dev does this, or follow-up agent with WebFetch).
- If trivial: rebase fork commits onto upstream, propose upstream PR if generally useful, drop fork in go.mod.
- If structural: keep fork for now, but track upstream and re-evaluate quarterly.

**No code change in Hylla** beyond go.mod replace-directive removal. Adapter `internal/adapters/enrich/fantasy/` stays as-is.

### §6.2 — If switching (Scenario B1 — openai-go v3)

Concrete migration steps (estimated; not in-session-validated since hylla-next has no enrichment adapter yet — branch is pre-MVP rebuild):

1. **Port name** — rename `internal/adapters/enrich/fantasy/` → `internal/adapters/enrich/openai_compat/` (or similar; the port name should not encode the SDK).
2. **Client constructor** — `openai.NewClient(option.WithBaseURL(providerBaseURL), option.WithAPIKey(apiKey))`.
3. **Chat** — `client.Chat.Completions.New(ctx, openai.ChatCompletionNewParams{...})` for non-streaming; `NewStreaming` for streaming.
4. **Structured output** — add `github.com/invopop/jsonschema`; build schema-from-Go-type via reflector; pass via `ResponseFormat.OfJSONSchema` with `Strict: true` where provider supports.
5. **Embeddings** — `client.Embeddings.New(ctx, openai.EmbeddingNewParams{Input: ..., Model: ...})`.
6. **Repair pipeline** — re-implement `extractRepairText` / `salvageObjectFailure` / `normalizeJSONPayload` on top of raw `chat.Choices[0].Message.Content`. Estimated 200-400 LOC.
7. **Streaming meta** — convert raw stream events → Hylla's typed meta-delta envelope (tool calls, reasoning deltas). Estimated 100-200 LOC.
8. **Provider-cost telemetry** — write per-provider cost extractor (OpenRouter cost lives in response.X-OpenRouter-Cost-USD header; UNVERIFIED in-session). Estimated 50-100 LOC per provider.
9. **Tests** — rewrite stub-based tests against openai-go's `client.Chat` / `client.Embeddings` shapes. Stub-by-interface friendly since openai-go accepts an HTTP `http.Client` via `option.WithHTTPClient`.

Estimated total: **600-1200 LOC adapter rewrite**, including tests. **Heavy compared to Scenario A.**

### §6.3 — If switching (Scenario B2 — langchaingo)

Similar shape to B2, with these differences:

1. **Chat** — `llm, _ := openai.New(openai.WithBaseURL(...), openai.WithToken(...)); llm.GenerateContent(ctx, messages, ...)`.
2. **Embeddings** — `embedder, _ := embeddings.NewEmbedder(llm); embedder.EmbedDocuments(ctx, docs)` for batched.
3. **Structured output** — `llms.WithJSONMode()` for JSON-mode (NOT strict-schema). For strict-schema, drop to lower-level openai sub-pkg directly. **This split argues against B2 if strict-schema is the goal.**
4. **Tool calls** — `llms.WithTools(...)`. UNVERIFIED in retrieved snippets.

Estimated total: **500-900 LOC adapter rewrite**. Slightly less than B1 because of batched-embeddings convenience + multi-provider abstraction; partially-offset by JSON-mode vs strict-schema gap.

### §6.4 — Cross-scenario gotchas

All B paths require:

- License verification (axis e) BEFORE merge.
- Test fixtures updated (current fantasy tests stub `fantasyai.Provider` + `fantasyai.EmbeddingProvider` — see Hylla `stubProvider` + `stubEmbeddingProvider` + `stubLanguageModel` + `stubEmbeddingModel` in `client_test.go`). New adapter needs equivalent stubs against the new library's interfaces.
- Provider-config registry shape may shift: `ProviderConfig` struct (`internal/core/config.go`) currently encodes fantasy-driver-specific fields ("Responses API", "skipping auth", "Azure / Google / Vertex / Anthropic" regional settings). If switching to thin SDK + Hylla-side dispatch, `ProviderConfig` may grow per-provider sub-structs.

---

## §7 — UNKNOWNS

Routed for orch follow-up / dev decision:

### §7.1 — Environment-permission UNKNOWNS

- **WebSearch + WebFetch denied at environment level.** Every "live internet" axis (last-commit dates, star counts, recent issue trackers, release cadence, repo-README content, GitHub-rendered license-file text) is unverified. **Resolution path**: dev grants permission OR dispatches a follow-up Stream F.2 in an environment where WebSearch/WebFetch are allowed.
- **`bash find` outside `polyglot-foundation/` working dir denied.** Go module cache (`~/go/pkg/mod/charm.land/fantasy@...`) cannot be inspected for fork-source-content. **Resolution path**: dev inspects manually OR runs the research from a session with broader bash scope.

### §7.2 — Library-specific UNKNOWNS

- **dev's fantasy fork delta vs upstream** — unverifiable; size of fork-maintenance burden unknown.
- **`option.WithBaseURL` for openai-go v3** — Context7 retrieved Azure-specific endpoint config (`azure.WithEndpoint`) but not a verbatim `option.WithBaseURL` example for generic OpenAI-compat. Expected to exist (standard SDK convention; langchaingo's openai sub-pkg demonstrates the pattern) but UNVERIFIED in retrieved snippets. **Resolution path**: query Context7 with budget OR check upstream openai-go v3 README.
- **License for every candidate** (axis e) — none verified in-session. **Resolution path**: WebFetch each repo's LICENSE file OR dev confirms from local knowledge.
- **Maintenance freshness** (axis d) — last commit / release cadence / open-issue triage health UNVERIFIED for every candidate. **Resolution path**: live-internet pass.
- **`sashabaranov/go-openai` deep evaluation** — Context7 query-docs budget exhausted before reaching this candidate. **Resolution path**: live-internet OR additional Context7 budget on a follow-up.
- **eino + genkit-go deep evaluation** — same as above. Likely lower priority than top 3 (fantasy / openai-go / langchaingo) for Hylla's use case.
- **langchaingo strict-schema vs JSON-mode** — retrieved snippets show `WithJSONMode()` only. Whether langchaingo has a strict-schema option (or whether consumer must drop to raw `llms/openai` for strict) UNVERIFIED.
- **Provider-cost telemetry equivalents** — OpenRouter cost extraction in openai-go / langchaingo NOT investigated. Fantasy bundles this; alternatives may or may not.
- **fantasy upstream maintenance status** — pseudo-version pin is Feb 2026; whether the project is still actively iterated or has stalled UNVERIFIED.

### §7.3 — Dev-decision UNKNOWNS

- **What's the actual fork-maintenance complaint?** Spawn prompt said "fantasy fork" → "find a better option." Whether the pain is (a) rebase debt against upstream, (b) feature requests upstream rejects, (c) bug-fix lag, (d) cosmetic preference is not in-session-knowable. Different pains have different resolutions.
- **Is strict-schema required, or is JSON-mode + parse-and-validate sufficient?** Current fantasy adapter has its own repair pipeline — implying strict-schema isn't relied on. If JSON-mode is fine, langchaingo's surface is enough.
- **Is OpenRouter cost telemetry a hard requirement?** Current Hylla extracts it; rebuild may or may not need to.

---

## §8 — File-update impact

Cross-referenced against `RESEARCH/FILE_UPDATE_TRACKER.md` (read in-session).

### §8.1 — DROP_5.3 SPEC text

**No impact.** Library choice is **OUT OF SCOPE for DROP_5.3** per orch spawn-prompt: "5.3 is markdown SPEC amendment; library choice is a builder-side concern for DROP_6+ code drops." This research informs DROP_6+, NOT 5.3.

### §8.2 — REFINEMENTS.md

**RECOMMENDED — add one post-MVP item under §7 UNKNOWNS resolution path.** Proposed entry (orch-direct edit during 5.3 closeout OR deferred to DROP_6 prep):

> **LLM-API-library evaluation follow-up.** Stream F (2026-05-14) flagged that fantasy-fork-vs-upstream and fantasy-vs-alternatives evaluation could not be completed in-session due to WebSearch/WebFetch denial. Routed: dev OR follow-up Stream F.2 in a permission-enabled session resolves §7 UNKNOWNS before any library-switch decision. Default under uncertainty: stay on fantasy (preferably upstream, not fork). DROP_6+ owner triggers this resolution before any enrichment adapter rewrite.

### §8.3 — POLYGLOT_GDD_DESIGN_NOTES.md

**No impact.** Library choice does not affect doc-side architecture, polyglot taxonomy, or determinism guarantees. The enrichment adapter is library-agnostic at the port level (`internal/ports/...`); the adapter is one layer below.

### §8.4 — SKETCH.md / PLAN.md / OWNERSHIP_CONTRACT.md

**No impact.** Same reasoning as §8.3 — port shape is library-independent. Adapter naming convention may need a one-line note: "enrichment adapter package names should not encode the SDK (`fantasy` is acceptable as a fork-of-charm.land/fantasy adapter; if rewrite, rename to neutral `openai_compat` or similar)." Orch decides if this warrants a SKETCH note or stays as an §8.2 REFINEMENTS item.

### §8.5 — FILE_UPDATE_TRACKER.md

**RECOMMENDED — append Stream F row** to "Research streams" table:

| Stream | Agent | Model | Status | Output path |
|---|---|---|---|---|
| F — LLM API library evaluation | `go-research-agent` | sonnet | **completed 2026-05-14 with explicit UNKNOWNS surface** | `RESEARCH/llm_api_lib.md` |

And under "Files affected by research findings — action list" → "Worktree-root authoring files" → `REFINEMENTS.md` row, append: "**+ Stream F (2026-05-14)**: LLM-API-library evaluation follow-up tracked for DROP_6+ resolution."

### §8.6 — Cross-format library license verifications table

**RECOMMENDED — append rows** for any LLM-API library candidate that survives further evaluation:

| Library | Affected by | Status |
|---|---|---|
| `charm.land/fantasy` (upstream, not fork) | Stream F | Pending license verify (likely MIT or Apache-2.0; UNVERIFIED in-session) |
| `github.com/openai/openai-go` v3 | Stream F | Pending license verify (likely Apache-2.0; UNVERIFIED in-session) |
| `github.com/tmc/langchaingo` | Stream F | Pending license verify (likely MIT; UNVERIFIED in-session) |

---

## Hylla Feedback

Hylla MCP answered every code-side question this research asked. Specifically:

- `hylla_search_keyword` on "fantasy" returned 6 highly-relevant results in single call — `Client`, `NewClient`, `Summarize`, `SummarizeStream`, `Embed`, `ProviderConfig`. Surface-shape extraction was direct.
- `hylla_node_full` on the fantasy adapter package returned `deps_package_versions` JSON with **exact pseudo-version pin** (`v0.0.0-20260219222711-d1be5103494b`) — would have required `cat go.mod` (denied) otherwise.
- `contains_ids` listed all 60+ adapter symbols including private helpers (`extractRepairText`, `salvageObjectFailure`, `applyOpenRouterProviderCost`) — surface-coverage was complete.

**Zero Hylla misses on this research.** Every Hylla query returned actionable results on first attempt. No fallback to LSP / Read / Grep was needed for the fantasy-side investigation.

**Environment-level gripes** (NOT Hylla MCP issues):

- WebSearch + WebFetch denial blocked every live-internet axis. This research's value is **structurally lower** than Streams A-E (which had WebFetch unrestricted) because of this. Future research-spawn prompts targeting library evaluation MUST verify WebSearch/WebFetch are permitted before dispatch, OR scope the research to "Context7-only / Hylla-only" up front so the spawn prompt expectations match the budget.
- `bash find` denied outside `polyglot-foundation/`. Module-cache inspection for `~/go/pkg/mod/charm.land/fantasy@...` would have resolved the fork-vs-upstream-delta UNKNOWN trivially. Sandbox scope is correct in principle but unhelpful for "audit dependency source" tasks.

---

**END Stream F deliverable.**
