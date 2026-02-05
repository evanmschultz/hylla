# Ingest Version Worklog

Date: 2026-02-05

Purpose
- Track investigation, decisions, and progress for ingest version logging + repo URL ingest work.
- Use this file as the sole progress log for this effort.

Sources Used (local paths)
- .tmp/fang
- .tmp/fang/example/main.go
- .tmp/huh
- .tmp/huh/examples/readme/main/main.go

Local Observations
- .tmp/fang: git clean, latest tag from git describe: v0.4.4, HEAD is 1 commit ahead.
- .tmp/huh: git clean, latest tag from git describe: v0.8.0, HEAD is 4 commits ahead.
- fang example shows Cobra + fang.Execute usage.
- huh example shows interactive prompts via huh.NewForm and groups.

Progress Log
- 2026-02-05: Collected repo state from .tmp/fang and .tmp/huh; reviewed example usage for fang/huh UX patterns.
- 2026-02-05: Implemented repo source resolution (GitHub URL support), temp clone state, repo version helpers, and updated ingest/inspect flows to include latest release/tag + module version + git describe in metadata/logs.
- 2026-02-05: Added interactive version selection helpers (huh), Cobra+Fang CLI wiring, and tests for version parsing and GitHub URL parsing.
- 2026-02-05: User ran `go get github.com/charmbracelet/x/cellbuf@latest` to resolve Charm x dependency mismatch; removed temporary `third_party/` patch attempt.
- 2026-02-05: Switched ingest temp clone base to OS user cache with config/CLI overrides; updated config examples and README notes.
- 2026-02-05: Removed CLI info/error logging around fang-rendered help and usage errors to keep error output clean.
- 2026-02-05: Added interactive Huh-based menu flow for running inspect/MCP/LLM config with selectable options.
- 2026-02-05: Expanded interactive menu prompts and help text with clear explanations and advanced override guidance.
- 2026-02-05: Reworked interactive menu into a single Huh form with back navigation and help hints.
- 2026-02-05: Trimmed interactive menu descriptions to reduce footer spacing, scoped advanced hint to the first menu, and moved repo input validation to post-submit to keep back navigation available.
