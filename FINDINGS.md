# Hylla MCP Fang Findings (Rerun)

Start time: 2026-02-06T00:00:45Z
Repo: .tmp/fang (local)
Repo ref: github.com/charmbracelet/fang@main
Graph: local

## Goals
- Re-run the full Fang MCP validation from scratch with 100% coverage.
- Enumerate every node and edge captured for the repo and verify structural accuracy.
- Verify summary/docstring quality for every node (or record absence/failures).
- Cross-check edge accuracy against source code and ensure examples include code edges.

## Current Code Status (verified)
- Verified_at_utc: 2026-02-07T06:36:06Z
- Checked_commit: 71b6070
- Scope: repository code audit against findings-derived issues (no new ingest run in this section).

| Issue | Status | Notes |
| --- | --- | --- |
| GoDoc-only docstring extraction | not_fixed | `decl.Doc` is still accepted directly, so non-GoDoc leading comments can become docstrings. |
| External docs are docstrings (not hover payloads) | partially_fixed | External docs are sourced from parsed docstrings, but hover code path still exists as dead code. |
| Remove hover for external docs | not_fixed | `fileCache.ExternalDoc` remains present and callable, though currently unused. |
| Prompt external docs must be docstring-only (no dependency placeholders) | not_fixed | Prompt builder still injects dependency-name entries with empty summaries. |
| Selector-level external doc mapping correctness | not_fixed | Mapping can still drift for external symbols; no guard/fix landed. |
| important_comments marker enforcement (TODO/FIXME/DEPRECATED/WARNING/NOTE) | not_fixed | Guardrail still validates source presence but not marker policy. |
| Prompt budget behavior (drop-only + 70% cap + failure artifact) | fixed | Behavior matches expected design. |
| Graph nav duplicate exposure | not_fixed | Tool still returns raw `response` alongside deduped `results`; clients can still show duplicates if they read raw payload. |
| Retrieval regression metrics harness | not_fixed | No automated hit-rate/MRR regression harness found. |

Current quality call:
- Findings remain directionally correct, but most proposed fixes are still pending implementation.
- The only clearly implemented behavior from the fixes list is prompt-budget enforcement.

## Run Log

### Step 0: Rerun Setup
- Ingest: `hylla_ingest` reported full enrichment already ingested for commit `3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1`.

### Step 1: Repo Overview (metadata + top-level nodes)
- `hylla_repo_overview` (include_summary=false) returned:
- Metadata:
- repo_ref: github.com/charmbracelet/fang@main
- current_snapshot: 1
- ingest_snapshot: 1
- ingest_snapshot_ledger: [{"VersionInt":1,"Commit":"3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1","Timestamp":1770334998}]
- last_structural_commit: 3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1
- last_enrichment_commit: 3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1
- latest_tag: v0.4.4
- module_version: v0.4.5-0.20251220172123-3b93b3b1c60f
- git_describe: v0.4.4-1-g3b93b3b
- enrichment_mode: full_enrichment
- summary_available: true
- embedding_mode: summary_content_docstring
- enrichment_status: complete
- enrichment_started_at: 2026-02-05T23:43:18.158147Z
- enrichment_ended_at: 2026-02-05T23:52:46.705356Z
- enrichment_models: {"Provider":"openai","Interface":"fantasy","Model":"gpt-5-mini","Version":"","Temperature":0}
- embedding_model: text-embedding-3-small
- processed_at: 2026-02-05T23:52:46.705356Z
- Project nodes (overview sample):
- project:github.com/charmbracelet/fang (docstring: "Package fang provides styling for cobra commands.")
- Package nodes (overview sample):
- github.com/charmbracelet/fang (docstring present)
- github.com/charmbracelet/fang_test (no docstring)
- github.com/charmbracelet/fang/example (docstring: "Package main is a fang example.")
- Block nodes (overview sample): returned a mixed sample; full enumeration captured in Step 2.
### Step 2: Node Inventory (projects, packages, files, blocks)
Projects (1 total):
- id=project:github.com/charmbracelet/fang | docstring=yes | parent_id=(none)

Packages (3 total):
- id=github.com/charmbracelet/fang | docstring=yes | parent_id=project:github.com/charmbracelet/fang
- id=github.com/charmbracelet/fang/example | docstring=yes | parent_id=project:github.com/charmbracelet/fang
- id=github.com/charmbracelet/fang_test | docstring=no | parent_id=project:github.com/charmbracelet/fang

Files (0 total):
- No `code.File` nodes found for this repo.

Blocks (56 total):
| ID | Kind | Parent | File | Docstring |
| --- | --- | --- | --- | --- |
| github.com/charmbracelet/fang/AnsiColorScheme | func | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/Codeblock | struct | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/ColorScheme | struct | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/ColorSchemeFunc | type_alias | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/DefaultColorScheme | func | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/DefaultErrorHandler | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | yes |
| github.com/charmbracelet/fang/DefaultTheme | func | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/ErrorHandler | type_alias | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/Execute | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/Option | type_alias | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/Program | struct | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/Styles | struct | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | yes |
| github.com/charmbracelet/fang/TestIsUsageError | func | github.com/charmbracelet/fang | `.tmp/fang/help_test.go` | no |
| github.com/charmbracelet/fang/WithColorSchemeFunc | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithCommit | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithErrorHandler | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithNotifySignal | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithTheme | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithVersion | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithoutCompletions | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithoutManpage | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/WithoutVersion | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | yes |
| github.com/charmbracelet/fang/buildVersion | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | no |
| github.com/charmbracelet/fang/calculateSpace | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/enableVirtualTerminalProcessing | func | github.com/charmbracelet/fang | `.tmp/fang/fang_other.go` | no |
| github.com/charmbracelet/fang/evalCmds | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | yes (non-GoDoc) |
| github.com/charmbracelet/fang/evalFlags | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/evalGroups | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/example/main | func | github.com/charmbracelet/fang/example | `.tmp/fang/example/main.go` | no |
| github.com/charmbracelet/fang/getKey | func | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | no |
| github.com/charmbracelet/fang/helpFn | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/isRedirect | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/isSubCommand | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/isUsageError | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | yes (non-GoDoc) |
| github.com/charmbracelet/fang/longPad | const | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/makeStyles | func | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | no |
| github.com/charmbracelet/fang/minSpace | const | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/mustColorscheme | func | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | no |
| github.com/charmbracelet/fang/otherArgsRe | var | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/redirectPrefixes | var | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/renderGroup | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/settings | struct | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | no |
| github.com/charmbracelet/fang/shaLen | const | github.com/charmbracelet/fang | `.tmp/fang/fang.go` | no |
| github.com/charmbracelet/fang/shortPad | const | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/styleExample | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/styleExamples | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | yes |
| github.com/charmbracelet/fang/styleUsage | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | yes |
| github.com/charmbracelet/fang/titleFirstWord | func | github.com/charmbracelet/fang | `.tmp/fang/theme.go` | no |
| github.com/charmbracelet/fang/width | var | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang/writeLongShort | func | github.com/charmbracelet/fang | `.tmp/fang/help.go` | no |
| github.com/charmbracelet/fang_test/TestSetup | func | github.com/charmbracelet/fang_test | `.tmp/fang/fang_test.go` | no |
| github.com/charmbracelet/fang_test/assertError | func | github.com/charmbracelet/fang_test | `.tmp/fang/fang_test.go` | no |
| github.com/charmbracelet/fang_test/assertNoError | func | github.com/charmbracelet/fang_test | `.tmp/fang/fang_test.go` | no |
| github.com/charmbracelet/fang_test/doExercise | func | github.com/charmbracelet/fang_test | `.tmp/fang/fang_test.go` | no |
| github.com/charmbracelet/fang_test/exercise | func | github.com/charmbracelet/fang_test | `.tmp/fang/fang_test.go` | no |
| github.com/charmbracelet/fang_test/toMkroot | func | github.com/charmbracelet/fang_test | `.tmp/fang/fang_test.go` | no |

### Step 3: Edge Inventory (every edge captured)
code.contains edges (4 parents):
- from=project:github.com/charmbracelet/fang -> children=[github.com/charmbracelet/fang, github.com/charmbracelet/fang/example, github.com/charmbracelet/fang_test]
- from=github.com/charmbracelet/fang/example -> children=[github.com/charmbracelet/fang/example/main]
- from=github.com/charmbracelet/fang_test -> children=[github.com/charmbracelet/fang_test/assertError, github.com/charmbracelet/fang_test/toMkroot, github.com/charmbracelet/fang_test/assertNoError, github.com/charmbracelet/fang_test/doExercise, github.com/charmbracelet/fang_test/exercise, github.com/charmbracelet/fang_test/TestSetup]
- from=github.com/charmbracelet/fang -> children=[github.com/charmbracelet/fang/minSpace, github.com/charmbracelet/fang/longPad, github.com/charmbracelet/fang/WithVersion, github.com/charmbracelet/fang/shaLen, github.com/charmbracelet/fang/WithoutVersion, github.com/charmbracelet/fang/isUsageError, github.com/charmbracelet/fang/WithoutManpage, github.com/charmbracelet/fang/DefaultErrorHandler, github.com/charmbracelet/fang/calculateSpace, github.com/charmbracelet/fang/DefaultColorScheme, github.com/charmbracelet/fang/WithErrorHandler, github.com/charmbracelet/fang/ColorScheme, github.com/charmbracelet/fang/evalFlags, github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/evalGroups, github.com/charmbracelet/fang/ColorSchemeFunc, github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/Codeblock, github.com/charmbracelet/fang/WithoutCompletions, github.com/charmbracelet/fang/WithCommit, github.com/charmbracelet/fang/renderGroup, github.com/charmbracelet/fang/TestIsUsageError, github.com/charmbracelet/fang/mustColorscheme, github.com/charmbracelet/fang/writeLongShort, github.com/charmbracelet/fang/shortPad, github.com/charmbracelet/fang/width, github.com/charmbracelet/fang/buildVersion, github.com/charmbracelet/fang/isSubCommand, github.com/charmbracelet/fang/makeStyles, github.com/charmbracelet/fang/ErrorHandler, github.com/charmbracelet/fang/evalCmds, github.com/charmbracelet/fang/styleUsage, github.com/charmbracelet/fang/isRedirect, github.com/charmbracelet/fang/WithNotifySignal, github.com/charmbracelet/fang/styleExamples, github.com/charmbracelet/fang/DefaultTheme, github.com/charmbracelet/fang/enableVirtualTerminalProcessing, github.com/charmbracelet/fang/titleFirstWord, github.com/charmbracelet/fang/redirectPrefixes, github.com/charmbracelet/fang/WithColorSchemeFunc, github.com/charmbracelet/fang/getKey, github.com/charmbracelet/fang/Execute, github.com/charmbracelet/fang/WithTheme, github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/styleExample, github.com/charmbracelet/fang/AnsiColorScheme, github.com/charmbracelet/fang/helpFn, github.com/charmbracelet/fang/otherArgsRe, github.com/charmbracelet/fang/settings]

code.depends_on edges (38 parents):
- from=github.com/charmbracelet/fang/AnsiColorScheme -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/Codeblock -> deps=[github.com/charmbracelet/fang/Program]
- from=github.com/charmbracelet/fang/ColorSchemeFunc -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/DefaultColorScheme -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/DefaultErrorHandler -> deps=[github.com/charmbracelet/fang/isUsageError, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/DefaultTheme -> deps=[github.com/charmbracelet/fang/DefaultColorScheme, github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/ErrorHandler -> deps=[github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/Execute -> deps=[github.com/charmbracelet/fang/DefaultErrorHandler, github.com/charmbracelet/fang/DefaultColorScheme, github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/mustColorscheme, github.com/charmbracelet/fang/buildVersion, github.com/charmbracelet/fang/makeStyles, github.com/charmbracelet/fang/enableVirtualTerminalProcessing, github.com/charmbracelet/fang/helpFn, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/Option -> deps=[github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/Styles -> deps=[github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/Codeblock]
- from=github.com/charmbracelet/fang/TestIsUsageError -> deps=[github.com/charmbracelet/fang/isUsageError]
- from=github.com/charmbracelet/fang/WithColorSchemeFunc -> deps=[github.com/charmbracelet/fang/ColorSchemeFunc, github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithCommit -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithErrorHandler -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/ErrorHandler, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithNotifySignal -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithTheme -> deps=[github.com/charmbracelet/fang/ColorScheme, github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithVersion -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithoutCompletions -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithoutManpage -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithoutVersion -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/buildVersion -> deps=[github.com/charmbracelet/fang/shaLen, github.com/charmbracelet/fang/getKey, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/calculateSpace -> deps=[github.com/charmbracelet/fang/minSpace]
- from=github.com/charmbracelet/fang/evalCmds -> deps=[github.com/charmbracelet/fang/styleUsage, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/evalFlags -> deps=[github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/helpFn -> deps=[github.com/charmbracelet/fang/calculateSpace, github.com/charmbracelet/fang/evalFlags, github.com/charmbracelet/fang/evalGroups, github.com/charmbracelet/fang/renderGroup, github.com/charmbracelet/fang/writeLongShort, github.com/charmbracelet/fang/width, github.com/charmbracelet/fang/evalCmds, github.com/charmbracelet/fang/styleUsage, github.com/charmbracelet/fang/styleExamples, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/isRedirect -> deps=[github.com/charmbracelet/fang/redirectPrefixes]
- from=github.com/charmbracelet/fang/makeStyles -> deps=[github.com/charmbracelet/fang/ColorScheme, github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/Codeblock, github.com/charmbracelet/fang/width, github.com/charmbracelet/fang/titleFirstWord, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/mustColorscheme -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/renderGroup -> deps=[github.com/charmbracelet/fang/longPad, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/settings -> deps=[github.com/charmbracelet/fang/ColorSchemeFunc, github.com/charmbracelet/fang/ErrorHandler]
- from=github.com/charmbracelet/fang/styleExample -> deps=[github.com/charmbracelet/fang/Codeblock, github.com/charmbracelet/fang/isSubCommand, github.com/charmbracelet/fang/isRedirect]
- from=github.com/charmbracelet/fang/styleExamples -> deps=[github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/styleExample]
- from=github.com/charmbracelet/fang/styleUsage -> deps=[github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/otherArgsRe]
- from=github.com/charmbracelet/fang/writeLongShort -> deps=[github.com/charmbracelet/fang/shortPad, github.com/charmbracelet/fang/width, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang_test/TestSetup -> deps=[github.com/charmbracelet/fang/WithVersion, github.com/charmbracelet/fang/WithoutVersion, github.com/charmbracelet/fang_test/assertError, github.com/charmbracelet/fang/WithoutManpage, github.com/charmbracelet/fang_test/toMkroot, github.com/charmbracelet/fang/WithErrorHandler, github.com/charmbracelet/fang/WithoutCompletions, github.com/charmbracelet/fang/WithCommit, github.com/charmbracelet/fang_test/assertNoError, github.com/charmbracelet/fang_test/doExercise, github.com/charmbracelet/fang_test/exercise, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang_test/doExercise -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/Execute]
- from=github.com/charmbracelet/fang_test/exercise -> deps=[github.com/charmbracelet/fang_test/assertError, github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang_test/assertNoError, github.com/charmbracelet/fang_test/doExercise]

code.depends_on_package edges (2 parents):
- from=github.com/charmbracelet/fang/example -> deps=[github.com/charmbracelet/fang]
- from=github.com/charmbracelet/fang_test -> deps=[github.com/charmbracelet/fang]

code.defines_value_of edges: none found for this repo.

### Step 4: External Docs + Important Comments Coverage
- `external_docs` present on 42 blocks (listed below).
- Blocks with `external_docs`:
- github.com/charmbracelet/fang/AnsiColorScheme
- github.com/charmbracelet/fang/Codeblock
- github.com/charmbracelet/fang/ColorScheme
- github.com/charmbracelet/fang/ColorSchemeFunc
- github.com/charmbracelet/fang/DefaultColorScheme
- github.com/charmbracelet/fang/DefaultErrorHandler
- github.com/charmbracelet/fang/DefaultTheme
- github.com/charmbracelet/fang/ErrorHandler
- github.com/charmbracelet/fang/Execute
- github.com/charmbracelet/fang/Program
- github.com/charmbracelet/fang/Styles
- github.com/charmbracelet/fang/TestIsUsageError
- github.com/charmbracelet/fang/WithNotifySignal
- github.com/charmbracelet/fang/WithTheme
- github.com/charmbracelet/fang/buildVersion
- github.com/charmbracelet/fang/calculateSpace
- github.com/charmbracelet/fang/enableVirtualTerminalProcessing
- github.com/charmbracelet/fang/evalCmds
- github.com/charmbracelet/fang/evalFlags
- github.com/charmbracelet/fang/evalGroups
- github.com/charmbracelet/fang/example/main
- github.com/charmbracelet/fang/getKey
- github.com/charmbracelet/fang/helpFn
- github.com/charmbracelet/fang/isRedirect
- github.com/charmbracelet/fang/isSubCommand
- github.com/charmbracelet/fang/isUsageError
- github.com/charmbracelet/fang/makeStyles
- github.com/charmbracelet/fang/mustColorscheme
- github.com/charmbracelet/fang/otherArgsRe
- github.com/charmbracelet/fang/renderGroup
- github.com/charmbracelet/fang/settings
- github.com/charmbracelet/fang/styleExample
- github.com/charmbracelet/fang/styleExamples
- github.com/charmbracelet/fang/styleUsage
- github.com/charmbracelet/fang/titleFirstWord
- github.com/charmbracelet/fang/width
- github.com/charmbracelet/fang/writeLongShort
- github.com/charmbracelet/fang_test/TestSetup
- github.com/charmbracelet/fang_test/assertError
- github.com/charmbracelet/fang_test/assertNoError
- github.com/charmbracelet/fang_test/doExercise
- github.com/charmbracelet/fang_test/exercise
- github.com/charmbracelet/fang_test/toMkroot

- `important_comments` present on 6 blocks:
- github.com/charmbracelet/fang/DefaultTheme -> note + deprecated comment from docstring
- github.com/charmbracelet/fang/WithTheme -> note + deprecated comment from docstring
- github.com/charmbracelet/fang/evalFlags -> multiline flag handling note
- github.com/charmbracelet/fang/example/main -> "This is where the magic happens."
- github.com/charmbracelet/fang/isUsageError -> hack warning + link
- github.com/charmbracelet/fang/styleExample -> //nolint:nestif

- Observations:
- `external_docs` payloads include large stdlib/third-party docstrings (e.g., Execute, DefaultColorScheme); docstrings are present but not size-trimmed, and prompts can still include dependency-name-only entries, which is misaligned with the strict docstring-only policy described in `FINDINGS_FANG.md`.
- `important_comments` includes docstring lines and lint directives, not just TODO/FIXME/NOTE markers.
- Follow-up: DQL spot-check of `github.com/charmbracelet/fang/Execute` shows `external_docs` entries are docstrings from stdlib/third-party (no hover signatures). However, some selector keys appear to map to incorrect docstrings (e.g., `github.com/spf13/cobra/CompletionOptions` vs `github.com/spf13/cobra/DisableDefaultCmd`), which suggests definition→docstring mapping can drift for external symbols.

### Step 5: Retrieval Path Checks (keyword, hybrid, vector, refs, graph nav)
Target A: `github.com/charmbracelet/fang/Execute`
- Keyword query: "Execute applies fang to the command and executes it" (limit 20)
- Result: Execute not present in top 20. Hit@1/3/10/20=no, MRR=0.
- Hybrid query (same text): identical to keyword; Execute not present in top 20.
- Vector (content): rank 16 (Hit@10=no, Hit@20=yes, MRR=0.0625).
- Vector (summary): rank 15 (Hit@10=no, Hit@20=yes, MRR=0.0667).
- Vector (docstring): rank 19 (Hit@20=yes, MRR=0.0526).
- Refs inbound: `github.com/charmbracelet/fang_test/doExercise`.
- Refs outbound: DefaultErrorHandler, DefaultColorScheme, Option, mustColorscheme, buildVersion, makeStyles, enableVirtualTerminalProcessing, helpFn, settings.
- Graph nav (`code.depends_on`, depth=2): total=36, unique=29, duplicates=7.

Target B: `github.com/charmbracelet/fang/Option`
- Keyword query: "Option changes fang settings" (limit 10)
- Result: Option rank 5 (Hit@1/3=no, Hit@10=yes, MRR=0.2).
- Hybrid query: same as keyword (keyword-only results).
- Vector (content): rank 3 (Hit@3=yes, MRR=0.333).
- Refs inbound: WithVersion, WithoutVersion, WithoutManpage, WithErrorHandler, WithoutCompletions, WithCommit, WithNotifySignal, WithColorSchemeFunc, WithTheme, Execute, doExercise, exercise.
- Refs outbound: settings.

Target C: `github.com/charmbracelet/fang/minSpace`
- Keyword query: "minSpace" (limit 10)
- Result: minSpace rank 1 (Hit@1=yes, MRR=1.0).
- Vector (content): rank 1 (Hit@1=yes, MRR=1.0).
- Refs inbound: calculateSpace.
- Refs outbound: none.

Note: Targets D–I use node_type=block, limit=20, keyword fields=docstring+content, vector field=content.

Target D: `github.com/charmbracelet/fang/DefaultErrorHandler`
- Keyword query: "DefaultErrorHandler is the default ErrorHandler implementation"
- Result: rank 4 (Hit@1/3=no, Hit@10=yes, Hit@20=yes, MRR=0.25).
- Hybrid query: same as keyword (rank 4).
- Vector (content): rank 3 (Hit@3=yes, Hit@10=yes, MRR=0.333).

Target E: `github.com/charmbracelet/fang/styleExample`
- Keyword query: "styleExample formats a single example line for a command using Codeblock styles"
- Result: not in top 20 (Hit@20=no, MRR=0).
- Hybrid query: same as keyword (not in top 20).
- Vector (content): rank 18 (Hit@10=no, Hit@20=yes, MRR=0.056).

Target F: `github.com/charmbracelet/fang/helpFn`
- Keyword query: "helpFn formats and writes help output with usage and examples"
- Result: rank 15 (Hit@10=no, Hit@20=yes, MRR=0.067).
- Hybrid query: same as keyword (rank 15).
- Vector (content): rank 19 (Hit@20=yes, MRR=0.053).

Target G: `github.com/charmbracelet/fang/makeStyles`
- Keyword query: "makeStyles constructs Styles from a ColorScheme"
- Result: rank 13 (Hit@10=no, Hit@20=yes, MRR=0.077).
- Hybrid query: same as keyword (rank 13).
- Vector (content): rank 9 (Hit@10=yes, MRR=0.111).

Target H: `github.com/charmbracelet/fang/buildVersion`
- Keyword query: "buildVersion returns a version string using build info and short commit"
- Result: rank 15 (Hit@10=no, Hit@20=yes, MRR=0.067).
- Hybrid query: same as keyword (rank 15).
- Vector (content): rank 10 (Hit@10=yes, MRR=0.1).

Target I: `github.com/charmbracelet/fang/width`
- Keyword query: "width returns terminal width with __FANG_TEST_WIDTH override"
- Result: rank 3 (Hit@3=yes, Hit@10=yes, MRR=0.333).
- Hybrid query: same as keyword (rank 3).
- Vector (content): rank 9 (Hit@10=yes, MRR=0.111).
### Step 6: Structure + Summary Quality Review (every block)
| ID | Summary Quality | Docstring Accuracy/Completeness (model) | Notes |
| --- | --- | --- | --- |
| github.com/charmbracelet/fang/AnsiColorScheme | accurate (partial detail) | accurate / partial |  |
| github.com/charmbracelet/fang/Codeblock | accurate (partial detail) | accurate / partial |  |
| github.com/charmbracelet/fang/ColorScheme | accurate (partial detail) | accurate / partial |  |
| github.com/charmbracelet/fang/ColorSchemeFunc | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/DefaultColorScheme | accurate (partial detail) | accurate / partial |  |
| github.com/charmbracelet/fang/DefaultErrorHandler | accurate (partial detail) | accurate / partial |  |
| github.com/charmbracelet/fang/DefaultTheme | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/ErrorHandler | accurate | partially_accurate / partial | Docstring reads accurate; model likely too strict. |
| github.com/charmbracelet/fang/Execute | accurate (partial detail) | partially_accurate / partial | Docstring is accurate but minimal; model marked partially_accurate. |
| github.com/charmbracelet/fang/Option | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/Program | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/Styles | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/TestIsUsageError | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/WithColorSchemeFunc | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/WithCommit | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/WithErrorHandler | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/WithNotifySignal | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/WithTheme | accurate | accurate / partial |  |
| github.com/charmbracelet/fang/WithVersion | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/WithoutCompletions | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/WithoutManpage | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/WithoutVersion | accurate | accurate / complete |  |
| github.com/charmbracelet/fang/buildVersion | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/calculateSpace | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/enableVirtualTerminalProcessing | accurate (non-windows stub) | not_applicable / not_applicable | Windows implementation exists in build-tagged file and is not captured here. |
| github.com/charmbracelet/fang/evalCmds | accurate | accurate / partial | Non-GoDoc comment captured as docstring. |
| github.com/charmbracelet/fang/evalFlags | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/evalGroups | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/example/main | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/getKey | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/helpFn | accurate (partial detail) | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/isRedirect | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/isSubCommand | accurate (see note) | not_applicable / not_applicable | Operator precedence could evaluate aliases even if cmd is nil; summary reflects intended logic. |
| github.com/charmbracelet/fang/isUsageError | accurate | accurate / partial | Non-GoDoc comment captured as docstring. |
| github.com/charmbracelet/fang/longPad | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/makeStyles | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/minSpace | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/mustColorscheme | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/otherArgsRe | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/redirectPrefixes | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/renderGroup | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/settings | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/shaLen | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/shortPad | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/styleExample | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/styleExamples | accurate | partially_accurate / partial | Docstring claims it prints Use + Example, but function only handles Example. |
| github.com/charmbracelet/fang/styleUsage | accurate | partially_accurate / partial | Docstring is minimal but correct; model marked partially_accurate. |
| github.com/charmbracelet/fang/titleFirstWord | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/width | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang/writeLongShort | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang_test/TestSetup | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang_test/assertError | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang_test/assertNoError | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang_test/doExercise | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang_test/exercise | accurate | not_applicable / not_applicable |  |
| github.com/charmbracelet/fang_test/toMkroot | accurate | not_applicable / not_applicable |  |

### Phase Notes (moved from PHASE11_LOG.md)
- Start time: 2026-02-06T00:00:45Z
- Scope: Fang MCP rerun with full node/edge inventory and structure/summary quality checks.
- 2026-02-06: Phase 11 started for comprehensive fang validation.
- 2026-02-06: Repo overview confirmed full enrichment, summaries, and embeddings available.
- 2026-02-06: Completed full node and edge inventory for fang; wrote comprehensive summary + structure review.
- 2026-02-06: Retrieval-path checks and external_docs/important_comments audit captured; noted remaining mismatches.
## Summary Actions (append-only)
- Initialized rerun and confirmed full enrichment already ingested for the current commit.
- Captured repo overview metadata; summaries and embeddings are available with full enrichment complete.
- Enumerated all projects/packages/blocks and verified full edge inventories (contains, depends_on, depends_on_package; defines_value_of absent as expected).
- Audited external_docs and important_comments coverage; policy mismatch persists due to large stdlib/third-party docstrings, dependency-name placeholders, and docstring-derived notes.
- Ran retrieval-path checks for Execute, Option, and minSpace; keyword/hybrid recall remains weak for Execute while vector ranks it only mid-pack.
- Completed per-block structure and summary review; summaries accurate overall with a few docstring-accuracy mismatches and non-GoDoc comments treated as docstrings.
- Moved Phase 11 notes into this findings file and removed the separate phase log.
- DQL spot-check verified `external_docs` are docstring-only but exposed mismatched selector docstrings for some external symbols.
- Extended retrieval checks to DefaultErrorHandler, styleExample, helpFn, makeStyles, buildVersion, and width; keyword/hybrid remains weak for several targets while vector ranks vary (styleExample/helpFn remain low).
