## Goal
Capture full LLM failure artifacts (including prompt and raw response) when structured summaries fail, so we can debug empty/invalid payloads without re-running expensive jobs.

## Scope (now)
- OSS/local runs only.
- Always include the full prompt in the artifact (no config flag).
- No retention or size limits yet.
- Only create files on failure.

## Storage (now)
- Directory: `.hylla/logs/llm-failures/`
- Add `.hylla/logs/` to `.gitignore` to avoid committing artifacts.

## Artifact contents
Write a single JSON file per failure with:
- `timestamp_utc`
- `repo_ref`
- `run_id`
- `node_type` (block/package/project)
- `node_id`
- `block_kind` (if block)
- `provider`, `model`, `interface`, `temperature`
- `error`
- `prompt`
- `raw_response` (the exact text from the LLM)
- `summary_schema` (optional but helpful for debugging)

## When to write
- Only on structured summary failures (parse errors, schema errors, empty summary).
- The directory should be created lazily inside the failure path, so it never exists on success.

## Implementation steps
1. Add a small failure-artifact writer in `internal/ingest/enrichment` (or a shared helper) that:
   - Takes metadata + prompt + raw response + error.
   - Creates `.hylla/logs/llm-failures/` only on failure.
   - Writes a JSON file named like `failure-<run_id>-<node_type>-<short_id>-<timestamp>.json`.
2. Wire it into the structured summary path:
   - When `summarizeStructured` fails due to invalid payload, call the writer with the prompt and raw response text.
   - Ensure we still return the original error after logging.
3. Update `.gitignore` with `.hylla/logs/`.

## Tests (minimal)
- Unit test for the writer (writes file and marshals expected fields).
- Integration test can be deferred; focus on ensuring it only triggers on failure.
