# Codex Allowlist Automation (Planned)

This document defines the planned CI automation that keeps
`resources/llm/structured_models.json` up to date, publishes the refreshed
runtime metadata JSON, and still ships micro releases so package-manager
installs stay current.

This is a **post-Phase 7 / Phase 7B** plan. We will walk through setup when we
get to implementation, including Codex setup in GitHub Actions.

## Bot Policy Checklist (Planned)

**Auto-commit is allowed only when ALL of the following are true:**

- The provider docs explicitly state schema-validated structured output
  (not JSON mode alone).
- The doc evidence is stable and linked in the allowlist entry.
- The model ID is unambiguous and matches the provider’s official naming.
- The change is additive only (no removals without human review).

**Open a PR or issue (no auto-commit) when ANY of the following are true:**

- Evidence is implied or ambiguous (JSON mode only, no schema validation).
- Docs are unclear, conflicting, or not provider-authored.
- The model naming does not match the provider’s canonical IDs.
- The update removes or changes an existing allowlist entry.

**Always include in PR/issue:**

- Model IDs detected
- Evidence URLs
- Proposed allowlist diff

## Goals

- Keep the structured-output allowlist current without manual updates.
- Require evidence for every allowlist entry (explicit schema-validated support).
- Ship micro releases whenever the allowlist changes.
- Make it easy to add new providers (data-driven config, not code edits).

## Why Micro Releases

The allowlist remains embedded in the Hylla binary as the offline fallback, but
Hylla now prefers refreshed runtime metadata from the published JSON cache when
available. Micro releases still matter because they refresh the embedded
fallback copy, keep offline users current, and version the canonical shipped
catalog alongside the runtime publication flow.

## References (provider APIs + docs)

Model list APIs (discovery only, not capability guarantees):

- OpenAI models API: https://platform.openai.com/docs/api-reference/models
- Anthropic models API: https://docs.anthropic.com/en/api/models-list
- OpenRouter models API: https://openrouter.ai/docs/overview/models
- Together models API: https://docs.together.ai/reference/models-1

Structured output / JSON schema guarantees (evidence):

- OpenAI structured outputs (supported schemas): https://platform.openai.com/docs/guides/structured-outputs/supported-schemas
- OpenAI structured outputs announcement: https://openai.com/index/introducing-structured-outputs-in-the-api/
- Anthropic structured outputs: https://docs.anthropic.com/en/docs/build-with-claude/structured-outputs
- OpenRouter structured outputs: https://openrouter.ai/docs/features/structured-outputs
- Together JSON mode (supported models): https://docs.together.ai/docs/json-mode

Prompt caching (policy + implementation):

- OpenAI prompt caching: https://platform.openai.com/docs/guides/prompt-caching
- Anthropic prompt caching: https://docs.anthropic.com/en/docs/build-with-claude/prompt-caching
- OpenRouter prompt caching: https://openrouter.ai/docs/features/prompt-caching
- Together dedicated endpoints (caching): https://docs.together.ai/docs/dedicated-inference

Codex in GitHub Actions:

- Codex GitHub Action: https://developers.openai.com/codex/github-action
- Action repo: https://github.com/openai/codex-action

## Workflow Overview (Daily)

1) **Fetch provider model lists**
   - Call each provider "list models" API and capture model IDs.
   - Compare against allowlist entries.
   - For Ollama, track both canonical library model IDs and the exact model tags
     Hylla documents for local or `:cloud` use. User-renamed local aliases
     created with Ollama are not exhaustively discoverable and should trigger a
     PR/issue or an explicit local override path instead of silent auto-allowlisting.

2) **Codex verification**
   - For each new model ID, Codex searches provider docs to verify
     *schema-validated* structured output support (not JSON mode alone).
   - Codex annotates the JSON with source URLs and notes.
   - If the docs do not explicitly guarantee schema validation, the model is
     rejected and no allowlist change is committed.

3) **Update allowlist**
   - Update `resources/llm/structured_models.json` with new entries + sources.
   - Preserve explicit Ollama alias/tag entries when Hylla docs/config examples
     use a runtime tag that differs from the upstream canonical provider model ID.
   - If evidence is weak or unclear, open a PR or issue instead of merging.

4) **Commit + release**
   - When Codex verification passes, commit directly to `main`.
   - Bump patch version, create a GitHub release, and update package managers
     (Brew tap, Scoop, apt/yum, etc).

5) **Notify**
   - Post a summary to the release notes with added/removed models and links.

## Hosted CI Boundary

The default GitHub-hosted `ci` workflow must keep one always-on deterministic
gate and may add conditional hosted live coverage only when relevant files
changed:

- deterministic `mage check` is always on
- hosted live provider/MCP checks run only when the changed-file detector says
  the LLM-sensitive surface changed
- no Ollama daemon dependency
- no `ollama signin` dependency
- no requirement for a developer-local `.hylla/config.toml`
- no workflow-level path gating for required checks; use a detector job plus
  job-level `if:` conditions instead

`mage check` is the hosted-runner gate. Live provider coverage belongs in:

- conditional GitHub-hosted jobs that use a CI-owned config + GitHub Secrets for
  provider-backed PR coverage
- local `mage integration` runs
- future nightly/manual self-hosted workflows for Ollama-backed checks

## Why evidence-first is required

Provider model lists do **not** indicate structured-output capability. A model
exists does not mean it supports schema-validated responses. The allowlist must
only include models with **explicit** documentation stating that the provider
will validate JSON against a schema (or equivalent strict tool output).

If documentation is ambiguous, the bot must open a PR or issue instead of
auto-committing.

## Codex In GitHub Actions (Planned)

Use the official Codex GitHub Action for CI tasks. The action installs Codex,
starts the proxy when an API key is provided, and runs `codex exec` with a
prompt file or inline instructions.

Key points:

- Store the OpenAI key as `OPENAI_API_KEY` in GitHub Secrets.
- Restrict the workflow to a trusted bot account (no forks).
- Run in a restricted sandbox and drop sudo.
- Lock down workflow triggers to trusted users/bots.

## Provider Adapter Spec (Planned)

Add a data-driven adapter config so new providers are easy to include. This
keeps the bot extensible and prevents code churn when adding providers like
DeepSeek direct or other OpenAI-compatible endpoints.

Example shape (illustrative):

```
providers:
  - id: openai
    provider_type: openai
    list_models_endpoint: https://api.openai.com/v1/models
    docs_sources:
      - https://platform.openai.com/docs/guides/structured-outputs
    structured_output_evidence_rules:
      - must_match: "structured outputs"
      - must_match: "json_schema"

  - id: openrouter
    provider_type: openrouter
    list_models_endpoint: https://openrouter.ai/api/v1/models
    docs_sources:
      - https://openrouter.ai/docs/features/structured-outputs
```

Codex uses `docs_sources` to verify structured output guarantees and records the
final evidence URL in the allowlist entry. If a provider lacks explicit
structured-output guarantees, the entry is rejected and an issue is opened.

## Structured model allowlist schema

`resources/llm/structured_models.json` includes:

- `sources`: evidence URLs for structured output + prompt caching.
- `prompt_caching`: provider-specific policy summary.
- `models`: allowlisted models with `provider_type`, `model_id`, `mode`, `notes`.

The bot must update:

- `sources` when new official docs appear.
- `prompt_caching` when provider caching semantics change.
- `models` only when explicit structured-output guarantees are found.

## Release Automation (Planned)

When the allowlist changes:

- bump patch version (micro release)
- create GitHub release
- update Brew tap + other package manifests
- publish release notes with allowlist diff

This keeps `brew upgrade hylla` and other package manager updates current.

## Issue Reporting Policy (Planned)

MCP issue templates should include:

- installed Hylla version
- latest release at time of report
- confirmation that the user attempted to update

For allowlist misses, encourage users to update first, then file if the model
still fails after updating.

## Setup Walkthrough (Planned)

We will do a guided setup when ready:

1) Create an OpenAI API key for Codex and store it in GitHub Secrets as
   `OPENAI_API_KEY`.
2) Add the Codex GitHub Action workflow with daily schedule + manual dispatch.
3) Add any provider API keys needed for model discovery (if required).
4) Add the release automation steps (version bump + release + package update).
5) Run a dry run on a branch to confirm allowlist updates and evidence links.

We will walk through each step together, including the GitHub Actions setup.

## Security + Guardrails

- Require explicit evidence before allowlisting any model.
- If evidence is missing, open a PR or issue instead of committing to `main`.
- Rate-limit provider API calls and cache results.
- Keep the workflow scoped to a trusted bot account.

## Example Workflow (Draft)

This is a draft GitHub Actions workflow outline (for planning only):

```
name: Refresh structured model allowlist

on:
  schedule:
    - cron: "0 7 * * *"  # daily
  workflow_dispatch: {}

jobs:
  refresh-allowlist:
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - uses: actions/checkout@v4
      - uses: openai/codex-action@v1
        with:
          openai_api_key: ${{ secrets.OPENAI_API_KEY }}
      - name: Run allowlist updater
        run: |
          # codex exec ./scripts/refresh-allowlist.md (planned)
          # or: codex exec "instructions..."
      - name: Commit + push changes
        run: |
          # git commit + git push (bot identity)
```

We’ll replace the placeholder script/command with the real updater when the
implementation phase begins.
