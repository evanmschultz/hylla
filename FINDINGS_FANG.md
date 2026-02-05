# Hylla MCP Fang Findings

Start time: 2026-02-05T04:42:54Z
Repo: .tmp/fang (local)
Repo ref: github.com/charmbracelet/fang@main
Graph: local

## Goals
- Validate MCP workflows end-to-end for the fang repo (ingest metadata, node inventory, edge inventory, and retrieval paths).
- Enumerate every node and edge captured for the repo, with explicit listings and cross-checks.
- Record findings incrementally after each investigation step.

## Run Log

### Step 1: Repo Overview (metadata + top-level nodes)
- `hylla_repo_overview` (include_summary=false) returned:
- Metadata:
- repo_ref: github.com/charmbracelet/fang@main
- current_snapshot: 0
- ingest_snapshot: 1
- ingest_snapshot_ledger: [{"VersionInt":1,"Commit":"3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1","Timestamp":1770265120}]
- last_structural_commit: 3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1
- last_enrichment_commit: 3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1
- latest_tag: v0.4.4
- summary_available: false
- Project nodes (overview sample):
- github.com/charmbracelet/fang (docstring: "Package fang provides styling for cobra commands.")
- Package nodes (overview sample):
- github.com/charmbracelet/fang (docstring present)
- github.com/charmbracelet/fang_test (no docstring)
- github.com/charmbracelet/fang/example (docstring: "Package main is a fang example.")
- Block nodes (overview sample): the overview returned a mixed sample; a full enumeration is captured below.
- Immediate note: `include_summary=true` fails with `summaries unavailable` for this repo; detailed checks follow.

### Step 2: Node Inventory (projects, packages, files, blocks)
Projects (1 total):
- id=github.com/charmbracelet/fang | docstring=yes | parent_id=github.com/charmbracelet/fang

Packages (3 total):
- id=github.com/charmbracelet/fang | docstring=yes | parent_id=github.com/charmbracelet/fang
- id=github.com/charmbracelet/fang_test | docstring=no | parent_id=github.com/charmbracelet/fang
- id=github.com/charmbracelet/fang/example | docstring=yes | parent_id=github.com/charmbracelet/fang

Files (0 total):
- No `code.File` nodes found for this repo.

Blocks (56 total):
- id=github.com/charmbracelet/fang/WithoutCompletions | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/DefaultTheme | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes (deprecated note)
- id=github.com/charmbracelet/fang/DefaultErrorHandler | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=yes
- id=github.com/charmbracelet/fang/Program | kind=struct | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes
- id=github.com/charmbracelet/fang/makeStyles | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=no
- id=github.com/charmbracelet/fang/shaLen | kind=const | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=no
- id=github.com/charmbracelet/fang_test/toMkroot | kind=func | parent_id=github.com/charmbracelet/fang_test | file=`.tmp/fang/fang_test.go` | docstring=no
- id=github.com/charmbracelet/fang/example/main | kind=func | parent_id=github.com/charmbracelet/fang/example | file=`.tmp/fang/example/main.go` | docstring=no
- id=github.com/charmbracelet/fang/evalCmds | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=yes
- id=github.com/charmbracelet/fang/getKey | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=no
- id=github.com/charmbracelet/fang/styleExample | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/isSubCommand | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/ErrorHandler | kind=type_alias | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/buildVersion | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=no
- id=github.com/charmbracelet/fang/titleFirstWord | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=no
- id=github.com/charmbracelet/fang/WithCommit | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/WithTheme | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes (deprecated note)
- id=github.com/charmbracelet/fang_test/assertNoError | kind=func | parent_id=github.com/charmbracelet/fang_test | file=`.tmp/fang/fang_test.go` | docstring=no
- id=github.com/charmbracelet/fang/calculateSpace | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/AnsiColorScheme | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes
- id=github.com/charmbracelet/fang/WithoutVersion | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/enableVirtualTerminalProcessing | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang_other.go` | docstring=no
- id=github.com/charmbracelet/fang/styleExamples | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=yes
- id=github.com/charmbracelet/fang/WithoutManpage | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/Styles | kind=struct | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes
- id=github.com/charmbracelet/fang/mustColorscheme | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=no
- id=github.com/charmbracelet/fang/WithColorSchemeFunc | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/minSpace | kind=const | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/writeLongShort | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/ColorSchemeFunc | kind=type_alias | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/helpFn | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/WithErrorHandler | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/settings | kind=struct | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=no
- id=github.com/charmbracelet/fang/isRedirect | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/shortPad | kind=const | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/DefaultColorScheme | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes
- id=github.com/charmbracelet/fang_test/doExercise | kind=func | parent_id=github.com/charmbracelet/fang_test | file=`.tmp/fang/fang_test.go` | docstring=no
- id=github.com/charmbracelet/fang/evalGroups | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/ColorScheme | kind=struct | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes
- id=github.com/charmbracelet/fang/WithVersion | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang_test/exercise | kind=func | parent_id=github.com/charmbracelet/fang_test | file=`.tmp/fang/fang_test.go` | docstring=no
- id=github.com/charmbracelet/fang/styleUsage | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=yes
- id=github.com/charmbracelet/fang/longPad | kind=const | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/TestIsUsageError | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help_test.go` | docstring=no
- id=github.com/charmbracelet/fang/Codeblock | kind=struct | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/theme.go` | docstring=yes
- id=github.com/charmbracelet/fang/redirectPrefixes | kind=var | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/WithNotifySignal | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang_test/TestSetup | kind=func | parent_id=github.com/charmbracelet/fang_test | file=`.tmp/fang/fang_test.go` | docstring=no
- id=github.com/charmbracelet/fang/isUsageError | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=yes
- id=github.com/charmbracelet/fang/otherArgsRe | kind=var | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang_test/assertError | kind=func | parent_id=github.com/charmbracelet/fang_test | file=`.tmp/fang/fang_test.go` | docstring=no
- id=github.com/charmbracelet/fang/evalFlags | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/Option | kind=type_alias | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes
- id=github.com/charmbracelet/fang/renderGroup | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/width | kind=var | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/help.go` | docstring=no
- id=github.com/charmbracelet/fang/Execute | kind=func | parent_id=github.com/charmbracelet/fang | file=`.tmp/fang/fang.go` | docstring=yes

### Step 3: Edge Inventory (every edge captured)
code.contains edges (3 parents):
- from=github.com/charmbracelet/fang/example -> children=[github.com/charmbracelet/fang/example/main]
- from=github.com/charmbracelet/fang_test -> children=[github.com/charmbracelet/fang_test/toMkroot, github.com/charmbracelet/fang_test/assertNoError, github.com/charmbracelet/fang_test/doExercise, github.com/charmbracelet/fang_test/exercise, github.com/charmbracelet/fang_test/TestSetup, github.com/charmbracelet/fang_test/assertError]
- from=github.com/charmbracelet/fang -> children=[github.com/charmbracelet/fang/WithoutCompletions, github.com/charmbracelet/fang/DefaultTheme, github.com/charmbracelet/fang/DefaultErrorHandler, github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/example, github.com/charmbracelet/fang/makeStyles, github.com/charmbracelet/fang/shaLen, github.com/charmbracelet/fang/evalCmds, github.com/charmbracelet/fang/getKey, github.com/charmbracelet/fang/styleExample, github.com/charmbracelet/fang/isSubCommand, github.com/charmbracelet/fang/ErrorHandler, github.com/charmbracelet/fang/buildVersion, github.com/charmbracelet/fang/titleFirstWord, github.com/charmbracelet/fang/WithCommit, github.com/charmbracelet/fang/WithTheme, github.com/charmbracelet/fang_test, github.com/charmbracelet/fang/calculateSpace, github.com/charmbracelet/fang/AnsiColorScheme, github.com/charmbracelet/fang/WithoutVersion, github.com/charmbracelet/fang/enableVirtualTerminalProcessing, github.com/charmbracelet/fang/styleExamples, github.com/charmbracelet/fang/WithoutManpage, github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/mustColorscheme, github.com/charmbracelet/fang/WithColorSchemeFunc, github.com/charmbracelet/fang/minSpace, github.com/charmbracelet/fang/writeLongShort, github.com/charmbracelet/fang/ColorSchemeFunc, github.com/charmbracelet/fang/helpFn, github.com/charmbracelet/fang/WithErrorHandler, github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/isRedirect, github.com/charmbracelet/fang/shortPad, github.com/charmbracelet/fang/DefaultColorScheme, github.com/charmbracelet/fang/evalGroups, github.com/charmbracelet/fang/ColorScheme, github.com/charmbracelet/fang/WithVersion, github.com/charmbracelet/fang/styleUsage, github.com/charmbracelet/fang/longPad, github.com/charmbracelet/fang/TestIsUsageError, github.com/charmbracelet/fang/Codeblock, github.com/charmbracelet/fang/redirectPrefixes, github.com/charmbracelet/fang/WithNotifySignal, github.com/charmbracelet/fang/isUsageError, github.com/charmbracelet/fang/otherArgsRe, github.com/charmbracelet/fang (self-edge), github.com/charmbracelet/fang/evalFlags, github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/renderGroup, github.com/charmbracelet/fang/width, github.com/charmbracelet/fang/Execute]

code.depends_on edges (38 parents):
- from=github.com/charmbracelet/fang/WithoutCompletions -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/DefaultTheme -> deps=[github.com/charmbracelet/fang/DefaultColorScheme, github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/DefaultErrorHandler -> deps=[github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/isUsageError]
- from=github.com/charmbracelet/fang/makeStyles -> deps=[github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/titleFirstWord, github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/ColorScheme, github.com/charmbracelet/fang/Codeblock, github.com/charmbracelet/fang/width]
- from=github.com/charmbracelet/fang/evalCmds -> deps=[github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/styleUsage]
- from=github.com/charmbracelet/fang/styleExample -> deps=[github.com/charmbracelet/fang/isSubCommand, github.com/charmbracelet/fang/isRedirect, github.com/charmbracelet/fang/Codeblock]
- from=github.com/charmbracelet/fang/ErrorHandler -> deps=[github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/buildVersion -> deps=[github.com/charmbracelet/fang/shaLen, github.com/charmbracelet/fang/getKey, github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/WithCommit -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/WithTheme -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/ColorScheme, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/calculateSpace -> deps=[github.com/charmbracelet/fang/minSpace]
- from=github.com/charmbracelet/fang/AnsiColorScheme -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/WithoutVersion -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/styleExamples -> deps=[github.com/charmbracelet/fang/styleExample, github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/WithoutManpage -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/Styles -> deps=[github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/Codeblock]
- from=github.com/charmbracelet/fang/mustColorscheme -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/WithColorSchemeFunc -> deps=[github.com/charmbracelet/fang/ColorSchemeFunc, github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/writeLongShort -> deps=[github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/shortPad, github.com/charmbracelet/fang/width]
- from=github.com/charmbracelet/fang/ColorSchemeFunc -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang/helpFn -> deps=[github.com/charmbracelet/fang/evalCmds, github.com/charmbracelet/fang/calculateSpace, github.com/charmbracelet/fang/styleExamples, github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/writeLongShort, github.com/charmbracelet/fang/evalGroups, github.com/charmbracelet/fang/styleUsage, github.com/charmbracelet/fang/evalFlags, github.com/charmbracelet/fang/renderGroup, github.com/charmbracelet/fang/width]
- from=github.com/charmbracelet/fang/WithErrorHandler -> deps=[github.com/charmbracelet/fang/ErrorHandler, github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/settings -> deps=[github.com/charmbracelet/fang/ErrorHandler, github.com/charmbracelet/fang/ColorSchemeFunc]
- from=github.com/charmbracelet/fang/isRedirect -> deps=[github.com/charmbracelet/fang/redirectPrefixes]
- from=github.com/charmbracelet/fang/DefaultColorScheme -> deps=[github.com/charmbracelet/fang/ColorScheme]
- from=github.com/charmbracelet/fang_test/doExercise -> deps=[github.com/charmbracelet/fang/Option, github.com/charmbracelet/fang/Execute]
- from=github.com/charmbracelet/fang/WithVersion -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang_test/exercise -> deps=[github.com/charmbracelet/fang_test/assertNoError, github.com/charmbracelet/fang_test/doExercise, github.com/charmbracelet/fang_test/assertError, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang/styleUsage -> deps=[github.com/charmbracelet/fang/Program, github.com/charmbracelet/fang/otherArgsRe]
- from=github.com/charmbracelet/fang/TestIsUsageError -> deps=[github.com/charmbracelet/fang/isUsageError]
- from=github.com/charmbracelet/fang/Codeblock -> deps=[github.com/charmbracelet/fang/Program]
- from=github.com/charmbracelet/fang/WithNotifySignal -> deps=[github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/Option]
- from=github.com/charmbracelet/fang_test/TestSetup -> deps=[github.com/charmbracelet/fang/WithoutCompletions, github.com/charmbracelet/fang_test/toMkroot, github.com/charmbracelet/fang/WithCommit, github.com/charmbracelet/fang_test/assertNoError, github.com/charmbracelet/fang/WithoutVersion, github.com/charmbracelet/fang/WithoutManpage, github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/WithErrorHandler, github.com/charmbracelet/fang_test/doExercise, github.com/charmbracelet/fang/WithVersion, github.com/charmbracelet/fang_test/exercise, github.com/charmbracelet/fang_test/assertError]
- from=github.com/charmbracelet/fang/evalFlags -> deps=[github.com/charmbracelet/fang/Styles]
- from=github.com/charmbracelet/fang/Option -> deps=[github.com/charmbracelet/fang/settings]
- from=github.com/charmbracelet/fang/renderGroup -> deps=[github.com/charmbracelet/fang/Styles, github.com/charmbracelet/fang/longPad]
- from=github.com/charmbracelet/fang/Execute -> deps=[github.com/charmbracelet/fang/DefaultErrorHandler, github.com/charmbracelet/fang/makeStyles, github.com/charmbracelet/fang/buildVersion, github.com/charmbracelet/fang/enableVirtualTerminalProcessing, github.com/charmbracelet/fang/mustColorscheme, github.com/charmbracelet/fang/helpFn, github.com/charmbracelet/fang/settings, github.com/charmbracelet/fang/DefaultColorScheme, github.com/charmbracelet/fang/Option]

code.depends_on_package edges (2 parents):
- from=github.com/charmbracelet/fang/example -> deps=[github.com/charmbracelet/fang]
- from=github.com/charmbracelet/fang_test -> deps=[github.com/charmbracelet/fang]

code.defines_value_of edges: none found for this repo.

### Step 4: External Docs Coverage (external_docs predicate)
- `external_docs` present on 24 blocks (no additional entries beyond the first 50 results).
- Blocks with `external_docs`:
- github.com/charmbracelet/fang/DefaultTheme
- github.com/charmbracelet/fang/DefaultErrorHandler
- github.com/charmbracelet/fang/Program
- github.com/charmbracelet/fang/makeStyles
- github.com/charmbracelet/fang_test/toMkroot
- github.com/charmbracelet/fang/example/main
- github.com/charmbracelet/fang/evalCmds
- github.com/charmbracelet/fang/getKey
- github.com/charmbracelet/fang/styleExample
- github.com/charmbracelet/fang/isSubCommand
- github.com/charmbracelet/fang/ErrorHandler
- github.com/charmbracelet/fang/buildVersion
- github.com/charmbracelet/fang/titleFirstWord
- github.com/charmbracelet/fang/TestIsUsageError
- github.com/charmbracelet/fang/Codeblock
- github.com/charmbracelet/fang/WithNotifySignal
- github.com/charmbracelet/fang_test/TestSetup
- github.com/charmbracelet/fang/isUsageError
- github.com/charmbracelet/fang/otherArgsRe
- github.com/charmbracelet/fang_test/assertError
- github.com/charmbracelet/fang/evalFlags
- github.com/charmbracelet/fang/renderGroup
- github.com/charmbracelet/fang/width
- github.com/charmbracelet/fang/Execute
- Observations:
- Several nodes have very large `external_docs` payloads (notably `titleFirstWord`, `example/main`, and `Execute`). This may impact prompt sizes if full enrichment is enabled.
- **Policy mismatch**: external docs are intended to store *only docstrings* and be used *only for summary help*. Current ingest stores hover/stdlib docs and placeholder strings, which exceeds the intended scope and leaks into prompts.

### Step 5: Retrieval Path Checks (keyword, hybrid, vector, refs, graph nav)
Target A: `github.com/charmbracelet/fang/Execute`
- Keyword query: "Execute applies fang to the command and executes it" (limit 20)
- Result: Execute not present in top 20. Hit@1=no, Hit@3=no, Hit@10=no, Hit@20=no, MRR=0.
- Hybrid query (same text): identical to keyword; Execute not present in top 20.
- Vector query: `hylla_search_vector` failed with `embeddings unavailable for github.com/charmbracelet/fang@main (embedding_mode=)`.
- Refs inbound (`hylla_refs_find`): github.com/charmbracelet/fang_test/doExercise
- Refs outbound (`hylla_refs_find`): DefaultErrorHandler, makeStyles, buildVersion, enableVirtualTerminalProcessing, mustColorscheme, helpFn, settings, DefaultColorScheme, Option

Target B: `github.com/charmbracelet/fang/Option`
- Keyword query: "Option changes fang settings" (limit 10)
- Result: Option not present in top 10. Hit@1=no, Hit@3=no, Hit@10=no, MRR=0.
- Hybrid query: same as keyword (no vector contribution).
- Vector query: blocked (embeddings unavailable error).

Target C: `github.com/charmbracelet/fang/minSpace`
- Keyword query: "minSpace" (limit 10)
- Result: minSpace ranked 2. Hit@1=no, Hit@3=yes, Hit@10=yes, MRR=0.5.
- Hybrid query: same as keyword (no vector contribution).
- Vector query: blocked (embeddings unavailable error).

Graph nav spot-check:
- `hylla_graph_nav` edge=contains, node=github.com/charmbracelet/fang, depth=2, limit=50
- Dedupe: total=60, unique=59, duplicates=1 (self-edge likely contributing).

Notes:
- Keyword search responses include `summary` fields even though `hylla_repo_overview` reports `summary_available=false` and ad-hoc DQL summary queries are blocked. This indicates a metadata mismatch between repo overview/guardrails and available summary data.
- Vector search is blocked by metadata even though `hylla_node_full` returned `content_embedding` for at least one block (see Step 6).

### Step 6: Node Full Spot-Check (embedding presence)
- `hylla_node_full` for `github.com/charmbracelet/fang/WithVersion` returned a `content_embedding` array on the node.
- This conflicts with DQL guardrail errors and vector search failures that report `embedding_mode=` and embeddings unavailable.
- Conclusion: embedding data exists on at least some nodes, but repo-level metadata is not advertising embeddings (or guardrails are incorrectly blocking them).

### Step 7: Hylla Fix Plan (prompt sizing, tokenizer, model metadata, test coverage)
Constraints and requirements:
- Docstrings only in prompts; summary optional (do not require summary to proceed).
- Include stdlib docstrings in prompts by default; drop stdlib docstrings when prompt exceeds 70% of model context window.
- If still too large, drop third-party docstrings (keep dep names).
- If still too large, return an error, stop the process, log it, and write the failure to the LLM call failure JSON (summary_failure_run_...).
- No `code.File` nodes in output for now.
- Update architecture + README notes for the new prompt sizing + tokenizer behavior.
- Use this file as the sole progress log; no separate phase log.
- Testing: use `just test-pkg` for changed packages; run `just check-llm` before final confirmation. No `just check` unless requested.

Implementation plan (pending):
- Add tokenizer support (tiktoken-go) and plumb a token counter into prompt sizing.
- Update `structured_models.json` to include an explicit context window for every model entry.
- Add prompt-size gating logic:
- Measure prompt tokens vs model context window.
- If >70%: build prompt without stdlib docstrings.
- If still too large: remove third-party docstrings (retain dep names only).
- If still too large: return error, log the failure, and append to the LLM failure JSON.
- Ensure stdlib + third-party deps names are always included even when docstrings are dropped.
- Update summary failure logging to `summary_failure_run_...` output (existing logic to reuse).
- Update architecture and README notes to document the new sizing behavior and model metadata requirements.
- Add/adjust tests to cover prompt sizing, docstring drops, failure logging, and JSON updates.
- Fix current compile/test failures and restore `just check-llm` to green; allow the one package at ~67% coverage.

Progress:
- Context7: tiktoken-go docs reviewed for encoding/token counting usage (pre-work requirement).
- Next: rerun `just test-pkg ./internal/cli` to confirm coverage >=70 after new tests.

### Step 7: Key Findings and Anomalies
- Metadata mismatch: `summary_available=false` in repo overview, but keyword search responses include `summary` fields. DQL summary queries are blocked with `summaries unavailable`, suggesting the repo metadata is out of sync with actual stored summary data.
- Embedding mismatch: `hylla_node_full` returned `content_embedding` for `WithVersion`, but vector search and DQL embedding queries are blocked with `embeddings unavailable (embedding_mode=)`.
- Self-edge in `code.contains`: project node `github.com/charmbracelet/fang` contains itself. This also shows up as one duplicate in graph nav dedupe (total=60, unique=59).
- `code.defines_value_of` edges absent for all nodes.
- No `code.File` nodes were ingested for this repo (all file_path data is stored directly on blocks).
- Keyword recall gaps: natural-language queries for `Execute` and `Option` failed to surface the intended targets in top 10/20 results, despite exact docstrings existing.
- External docs coverage is present on 24 blocks and includes large payloads that may impact prompt sizes for full enrichment runs.
- External docs policy mismatch: `external_docs` is supposed to be **docstring-only** and **summary-help-only**. Current storage includes hover/stdlib docs and placeholders, and prompt assembly consumes them directly.

### Step 8: Code Investigation (Issue vs Setting)
Summary/Embedding metadata mismatch:
- Classification: code issue (inspect path does not populate enrichment metadata).
- Evidence: `internal/cli/inspect.go` runs structural ingest and optional enrichment but never calls `updateRepoMetadata`; it only calls `updateRepoIngestMetadata` (ingest snapshot + last_*_commit). As a result, `enrichment_mode`, `summary_available`, and `embedding_mode` remain empty.
- Impact: `ensureQueryMetadata` in `internal/cli/mcp_tools.go` rejects summary/embedding queries when `summary_available=false` or `embedding_mode=none`, even if data exists.
- Not a setting: no config toggle controls this in inspect; the missing metadata is a code path gap.

Keyword search misses (Execute/Option queries):
- Classification: code limitation (query strategy), not a setting.
- Evidence: `buildKeywordFilter` in `internal/cli/mcp_queries.go` uses `anyofterms` over fields, which is known to perform poorly for natural-language queries. No query rewrite/term extraction exists.
- Setting influence: only field selection (`docstring`, `content`, `summary`) and query text can be changed; behavior is otherwise fixed.

Vector search blocked while embeddings exist:
- Classification: code issue (metadata gating).
- Evidence: `ensureVectorMetadata` in `internal/cli/mcp_tools.go` rejects vector search when repo metadata says `embedding_mode=none`; `hylla_node_full` shows `content_embedding` present for `WithVersion`, so the gating is inconsistent with actual stored data.
- Not a setting: embedding availability is determined by repo metadata, which inspect does not update.

Self-edge in `code.contains` for project/root package:
- Classification: code/modeling issue (ID collision between project and root package).
- Evidence: `projectIDForPackage` in `internal/ingest/structural/service.go` returns module path; for root package, this equals the package import path. `addContains` then records `pkg.ParentID -> pkg.ID`, producing a self-edge when both IDs are identical.
- Not a setting: no config alters this identity scheme.

`code.defines_value_of` edges missing:
- Classification: expected (not an issue for fang).
- Evidence: `collectDefinesValueEdges` in `internal/ingest/structural/service.go` only records edges for const/var with explicit types. The fang repo has only untyped top-level const/var declarations (e.g., `const shaLen = 7`, `var width = ...`, `var otherArgsRe = ...`, `var redirectPrefixes = ...`).
- Setting influence: none.

No `code.File` nodes:
- Classification: model limitation (not implemented).
- Evidence: there is no `core.File` type and no ingest logic for file nodes; file paths are stored on blocks only.
- Not a setting.

External docs policy mismatch (docstring-only intent):
- Classification: code/design gap.
- Evidence: `buildExternalRelations` in `internal/ingest/structural/service.go` stores `def.Doc` (hover content), stdlib fallback docs, and a placeholder string (`externalDocEmptyPlaceholder`). These are persisted to `external_docs` and are injected into prompts by `internal/ingest/enrichment/service.go`.
- Required policy: **store only docstrings** and **use only for summary help**. Do not persist hover blobs, stdlib fallback docs, or placeholders.
- Impact: prompt sizes balloon and content violates intended contract.
- Prompt/template mismatch: block templates explicitly render “External docs” and `PromptData` comments describe hover content. Even after storage fixes, templates and prompt wiring must be updated to reflect docstring-only policy.
  - Evidence: `resources/prompts/blocks/*.tmpl` includes an “External docs” section; `resources/prompts/store.go` documents ExternalDocs as hover content; `internal/ingest/enrichment/service.go` always injects ExternalDocs into block prompts.

### Step 9: Additional Code Issues (5 more)
1) Activation never runs in MCP/inspect paths
- Evidence: activation service exists (`internal/ingest/activation/service.go`), but no CLI or MCP ingest code invokes it. `rg -n "activation" internal/cli` returns no call sites.
- Symptom: `current_snapshot` remains 0 while `ingest_snapshot=1` in repo metadata, meaning activation state is never advanced.
- Classification: code gap (missing activation step), not a setting.

2) Project + root package ID collision merges node types
- Evidence: `projectIDForPackage` returns module path; for a root package this equals the package import path. In `WriteStructural` (`internal/adapters/storage/dgraph/storage.go`), `idToBlank` uses the ID as the key, so the project and package nodes with the same ID map to the same blank node and receive both `code.Project` and `code.Package` types.
- Symptom: self-edge in `code.contains` and ambiguous project/package boundaries.
- Classification: code/modeling issue, not a setting.

3) Keyword search leaks summary fields even when summaries are “unavailable”
- Evidence: `keywordSearchQuery` always selects `summary` in its DQL projection (`internal/cli/mcp_queries.go`), but `executeKeywordSearch` only enforces summary availability if the caller explicitly requests the `summary` field.
- Symptom: keyword results show summaries even when `summary_available=false` and summary DQL queries are blocked.
- Classification: code issue in search result projection + guardrail logic.

4) `node_full` bypasses summary/embedding guardrails
- Evidence: `buildNodeFullQuery` in `internal/cli/mcp_queries.go` uses `expand(_all_)` and returns all fields (including embeddings) without consulting `ensureQueryMetadata`.
- Symptom: embeddings are visible via `hylla_node_full` even when vector search/DQL guardrails report `embedding_mode=none`.
- Classification: code issue (inconsistent enforcement), not a setting.

5) External docs placeholder contaminates prompts
- Evidence: `externalDocEmptyPlaceholder` is injected for missing docs (`internal/ingest/structural/service.go`), and `buildExternalRelations` stores this placeholder as if it were real documentation.
- Symptom: enrichment prompts treat “Docstring empty; no comment available.” as actual external docs, increasing noise without a way to distinguish missing docs.
- Classification: code/design issue, not a setting.

### Step 10: Fix Proposals (priority order)
1) Fix inspect metadata drift (summaries/embeddings)
- Add `updateRepoMetadata` calls in `internal/cli/inspect.go` before/after enrichment, mirroring MCP ingest.
- For non-enrich inspect runs, explicitly set `enrichment_mode=structural_only`, `enrichment_status=skipped`, `summary_available=false`, `embedding_mode=none` to avoid ambiguous empty metadata.
- Expected effect: keyword/vector guardrails align with actual data, summaries/embeddings become queryable when present.

2) Add activation step after ingest
- Invoke `activation.Service.Activate` after successful enrichment (or after structural-only with `enrichment_status=skipped`), or at minimum advance `current_snapshot` to `ingest_snapshot` and update `processed_at`.
- Expected effect: repo metadata reflects an activated snapshot instead of leaving `current_snapshot=0`.

3) Eliminate project/package ID collision
- Change project IDs to a distinct namespace (e.g., `project:<repo_id>` or `repo_id + "::project"`) so projects and packages cannot share the same `id`.
- Alternatively, remove project nodes entirely if package root already represents the project, but then update MCP tools accordingly.
- Expected effect: no self-edge on `code.contains`, no type merging of `code.Project` and `code.Package` nodes.

4) Tighten keyword search summary handling
- Only request `summary` in keyword queries when summaries are actually available and requested. Otherwise omit from the DQL projection.
- Alternatively, strip `summary` fields from responses when summaries are unavailable to keep behavior consistent.
- Expected effect: search results stop leaking summaries when metadata says they’re unavailable.

5) Align `node_full` guardrails with summary/embedding availability
- Replace `expand(_all_)` with explicit field lists that conditionally include `summary`/embeddings based on repo metadata, or run `ensureQueryMetadata` before executing `node_full`.
- Expected effect: consistent enforcement across node_full and search endpoints.

6) Enforce external docs policy (docstring-only, summary-only)
- In `buildExternalRelations` (`internal/ingest/structural/service.go`), **store docstrings only**. Do not persist hover blobs, stdlib fallback docs, or placeholders.
  - Suggested change: use `definitionDocstring` only; if empty, skip storing the entry entirely.
- In prompt assembly (`internal/ingest/enrichment/service.go`), only use external docs for **summary help**. Do not inject external docs into prompts if not summarizing.
- Add size caps anyway: max docs per block and max bytes per doc to guard against unusually large docstrings.
- Update tests expecting hover fallback (e.g., `TestService_Ingest_ExternalDocsFallback`) to match docstring-only policy.
- Expected effect: external docs remain small, policy-compliant, and only used to assist summaries.

7) Update prompt templates + PromptData to match external-docs policy
- Rename or rewrite “External docs” sections in `resources/prompts/blocks/*.tmpl` to explicitly say **external docstrings (summary help only)** or remove the section if external context should never appear in prompts.
- Update `resources/prompts/store.go` comments to remove “hover content” wording for `ExternalDocs`.
- Gate inclusion in `internal/ingest/enrichment/service.go` so external docstrings are only added when summary help is needed (or never added, depending on final policy).
- Expected effect: prompt text and behavior match the docstring-only contract; fewer oversized prompts.

### Step 11: Scope Updates + Plan (2026-02-05)
Decisions:
- External docs policy is docstring-only; summary use is optional. Stdlib docstrings must remain eligible for prompts.
- No `code.File` nodes for this phase.
- Use `FINDINGS_FANG.md` as the phase log.

New requirements to implement:
- Add a tokenizer and enforce prompt-size guardrails based on model context windows.
- Extend `resources/llm/structured_models.json` with `context_window` for every model entry (accurate per model).
- Prompt trimming rules:
  - If prompt >70% of context window, drop stdlib dependency docstrings (retain dependency names).
  - If still >70%, drop third-party dependency docstrings (retain dependency names).
  - If still too large, error, stop the process, log it, and write an LLM failure artifact JSON.
- Update `ARCHITECTURE.md` + `docs/README_NOTES.md` to reflect docstring-only external docs and prompt behavior.

Plan (updated):
1) Metadata alignment + activation
- Add `updateRepoMetadata` to `internal/cli/inspect.go` to mirror MCP ingest metadata updates.
- Invoke activation after ingest so `current_snapshot` advances and repo index/processed_at are updated.

2) Project/package ID collision
- Namespace project IDs (e.g., `project:<repo_id>`) and update contains edges to eliminate self-edges.

3) Search + node_full guardrails
- Suppress `summary` fields in keyword searches unless summaries are available and explicitly requested.
- Gate `node_full` fields by metadata instead of `expand(_all_)`.

4) External docs policy + templates
- Store external docs as docstrings only (no hover blobs, no placeholders).
- Update prompt templates and `PromptData` docs to reflect docstring-only external docs.
- Ensure external docstrings are used for summary help only.

5) Tokenizer + prompt budget
- Add tokenizer utilities and integrate prompt size checks for block summaries.
- Implement the 70% context window trimming rules and failure artifacts.
- Update block enrichment input loading to include stdlib/third-party dependency lists for trimming decisions.

6) Model allowlist context windows
- Add `context_window` to every entry in `structured_models.json` and parse it in `resources/llm/structured.go`.
- Use the context window in prompt budget logic.

7) Documentation + tests
- Update `ARCHITECTURE.md`, `docs/README_NOTES.md`, and in-code comments referencing hover-based external docs.
- Update/extend tests (external docs, prompt trimming, model allowlist).
- Run `just test-pkg` for affected packages (>=70% coverage).
- Run `just check-llm` before final confirmation.

Progress log:
- 2026-02-05: Added scope updates, decisions, and execution plan to `FINDINGS_FANG.md`.
- 2026-02-05: Clarifications confirmed:
  - Use best judgment for wildcard context windows and disputed model limits.
  - Anthropic Sonnet 4.5 should use general context window (200k).
  - LLM failure artifacts are saved as `summary_failure_run_...` via existing failure writer logic.
  - Use `FINDINGS_FANG.md` as the only phase log (no separate PHASE log).
- 2026-02-05: Updated project ID tests to use `project:` namespace and cleaned hover-related comments; pending tiktoken-go dependency, gofmt, `just test-pkg`, and `just check-llm`.
- 2026-02-05: Ran `just test-pkg ./internal/ingest/enrichment` (coverage 71.8%) and `./internal/ingest/structural` (77.5%). `./internal/ingest/activation` finished with 66.2% coverage, below the 70% threshold; remaining package tests and `just check-llm` paused until coverage is addressed.
- 2026-02-05: Fixed lint failure in `internal/cli/mcp_ingest.go` (removed ineffectual `latestTag` assignment and declared it once before use). Renamed failure artifacts to `summary_failure_run_...` and updated architecture/docs notes. `just check-llm` passed.
