# TypeScript 7 language server for Hylla ingest — research, 2026-09-19

Cascade kind=research. Read-only. Access date for every source: 2026-09-19.
Evidence tools: graphify 1 call (`query_graph` "LSP registry seed typescript…"); Context7 2 calls
(`resolve-library-id typescript-go` → `/microsoft/typescript-go`; `query-docs /microsoft/typescript-go`
"How to start the language server over stdio (--lsp --stdio) and which LSP features are supported").
Executed probes: a raw-JSON-RPC client (`scratchpad/probe/lsp_probe.py`, `lsp_probe_mnf.py`) against the
developer's global `tsc` 7.0.2, sending bage v0.9.0's exact `initialize` client capabilities. Probe >
docs > memory throughout.

## Repo state read (bytes)

- `crates/hylla-settings/seed/lsp_servers.json:13-65` — `javascript`, `tsx`, `typescript` each have ONE
  candidate: `"command": "typescript-language-server"`, `"args": ["--stdio"]`,
  `"install_hint": "npm install -g typescript-language-server typescript"`. No initializationOptions field
  exists in the seed shape (`command`, `args`, `install_hint` only).
- `.github/workflows/ci.yml:195-201` — `npm install -g typescript-language-server@6.0.0 typescript@6.0.3`,
  WHY: "the 7.x package ships no tsserver, which the language server drives"; `:221`
  `command -v typescript-language-server`. Node `26.8.2` (`:193`).
- `app/package.json:141` — `"typescript": "~6.0.3"` (devDependency, direct pin). `app/pnpm-workspace.yaml`
  has NO `typescript` catalog entry (rg: zero hits for `typescript|catalog`, exit 1) — the brief's
  "catalog" premise is wrong; the pin is in `package.json`.
- `crates/hylla-ingest/src/lsp/detect.rs:193-198,217-224` — candidates tried in order; FIRST candidate
  whose process merely SPAWNS wins ("success of the spawn is the whole proof"). No LSP handshake in
  detection.
- bage pinned `v0.9.0` (`Cargo.toml:45`; `Cargo.lock:350` → `977556aed41b13ad6aef1835e4b957d5c00d88a2`).
  bage `src/lsp.rs:1328-1347` `initialize` sends `rootUri` + client caps
  `definition/typeDefinition/implementation {linkSupport:true}`, `callHierarchy`, `typeHierarchy`; NO
  `initializationOptions` (rg count 0; positive control `callHierarchy` = 5). `:1363-1373`
  `require_capability` refuses a method whose server capability is absent/null/false →
  `LspError::Unsupported`. `:1738-1775` `await_ready` = poll `textDocument/definition` at a caller-given
  position until non-empty ("no `$/progress` token substitutes"). `:2708-2717` server→client requests
  answered `-32601`. Public client methods (`:1320-1979`): `initialize, did_open, did_close, rename,
  diagnostics, await_ready, definition, type_definition, prepare_call_hierarchy, outgoing_calls,
  implementation, prepare_type_hierarchy, supertypes, subtypes, close` — no `references`, no
  `incoming_calls`, no `documentSymbol`, no `workspace/symbol` wrappers.
- `crates/hylla-ingest/src/lsp/session.rs` today only spawns + `initialize`s (rg over non-test crates:
  no caller of `definition(`/`prepare_call_hierarchy`/`await_ready`).

## Claims

### C1 — TS 7 serves LSP via `tsc --lsp --stdio`; the npm package installs ONE bin, `tsc`. VERIFIED
- PRIMARY npm registry API `https://registry.npmjs.org/typescript/7.0.2`: `"bin": {"tsc": "bin/tsc"}`,
  `"engines": {"node": ">=16.20.0"}`, `"license": "Apache-2.0"`, `"deprecated": null`, platform binaries via
  `optionalDependencies` `"@typescript/typescript-darwin-arm64": "7.0.2"` etc. 6.0.3 by contrast:
  `"bin": {"tsc": "bin/tsc", "tsserver": "bin/tsserver"}`.
- PRIMARY source via Context7 `/microsoft/typescript-go` (`cmd/tsgo/main.go`): `case "--lsp": return
  runLSP(args[1:])` and `if !*stdio { fmt.Fprintln(os.Stderr, "only stdio is supported")`.
- PRIMARY README `https://github.com/microsoft/typescript-go`: "For TypeScript 7.0 RC and later, the command
  name is `tsc`." Repo: "This was the staging repo for the TypeScript 7.0 release during the native port
  process, which is now completed!" (archived; development continues in microsoft/TypeScript).
- Installed shim `/opt/homebrew/lib/node_modules/typescript/lib/tsc.js:8-11`: `process.execve(exe, [exe,
  ...process.argv.slice(2)])` — on Node > 22.15 the node shim REPLACES itself with the native binary
  (same PID), so `server_pid`/killpg target the real server.
- EXECUTED: `tsc --lsp --stdio` → `serverInfo {'name': 'typescript-go', 'version': '7.0.2'}`.
- EXECUTED control: TS 6.0.3 `app/node_modules/.bin/tsc --lsp --stdio` → `error TS5023: Unknown compiler
  option '--lsp'.`; under the probe client the `initialize` got no answer (30 s timeout).
- `tsgo` is the PREVIEW name (`@typescript/native-preview`, latest `7.0.0-dev.20260707.2` per registry
  API); nvim-lspconfig marks `tsgo` "deprecated in favor of `tsc`" (SECONDARY, WebFetch of
  `https://raw.githubusercontent.com/neovim/nvim-lspconfig/master/lsp/tsgo.lua`).

### C2 — LSP feature coverage relevant to Hylla (tsc 7.0.2, executed with bage's client caps). VERIFIED
EXECUTED on a 2-file TS project with tsconfig and a 2-file plain-JS project with NO jsconfig:

| Method | TS | JS (no jsconfig) |
|---|---|---|
| `definitionProvider` cap | `true` | `true` |
| `textDocument/definition` (cross-file) | LocationLink to `lib.ts` in 0.03 s | LocationLink to `lib.js` in 0.02 s |
| `textDocument/references` | locations returned | locations returned |
| `prepareCallHierarchy` + `callHierarchy/outgoingCalls` | `run` → `helper` in `lib.ts` | `run` → `helper` in `lib.js` |
| `callHierarchy/incomingCalls` | `helper` ← `run` | `helper` ← `run` |
| `textDocument/implementation` | `Shape` → `Square` | n/a (no interface) |
| `typeHierarchyProvider` cap | **`null`** | **`null`** |
| `textDocument/prepareTypeHierarchy` | **`{"code": -32600, "message": "InvalidRequest"}`** | — |
| `documentSymbol` | flat `SymbolInformation` (client did not claim hierarchical) | same |
| `workspace/symbol` | `helper` found | `helper` found |
| `declarationProvider` cap | `null` | `null` |
| `positionEncoding` | `"utf-16"` (matches bage's UTF-16 default) | same |

- Server→client traffic observed: `textDocument/publishDiagnostics`, `window/logMessage` notifications and
  a `client/registerCapability` REQUEST. Re-run answering it `-32601` exactly as bage does
  (`lsp_probe_mnf.py`) — definition, call hierarchy, implementation all still answered. VERIFIED.
- No `$/progress`/`window/workDoneProgress/create` observed (client declared no `window.workDoneProgress`).
- Context7 `/microsoft/typescript-go` `internal/lsp/server.go` handler map agrees: registers
  `TextDocumentDefinitionInfo`, `TextDocumentReferencesInfo`, `TextDocumentImplementationInfo`,
  `TextDocumentPrepareCallHierarchyInfo`, `CallHierarchyIncomingCallsInfo`,
  `CallHierarchyOutgoingCallsInfo`, `WorkspaceSymbolInfo`, `TextDocumentDocumentSymbolInfo`; no
  type-hierarchy handler; `DeclarationProvider` absent.
- PRIMARY LSP 3.17 spec `https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/`:
  capability names `callHierarchyProvider`, `typeHierarchyProvider`; "A missing property should be
  interpreted as an absence of the capability." → bage's `require_capability` will return
  `LspError::Unsupported` for `prepare_type_hierarchy` on tsc 7 without sending it. Correct, loud.
- **Gap:** no type hierarchy in TS 7.0.2. Whether upstream tracks it: UNVERIFIED — one GitHub search
  (`typescript-go "type hierarchy"`) returned no microsoft result. Whether tsserver-based
  typescript-language-server serves type hierarchy: UNVERIFIED — not checked. `implementation` covers the
  interface→class direction.
- **Gap (tooling, not LSP):** PRIMARY 7.0 announcement: "TypeScript 7 does not yet expose a stable
  programmatic API … We expect TypeScript 7.1 to ship with a new (and different) API." Irrelevant to LSP
  ingest; relevant to tsserver plugins/Vue/Svelte/Astro tooling.
- JS/JSDoc: PRIMARY announcement notes JS analysis was reworked ("values cannot substitute for types,
  and Closure-style syntax is no longer supported" — WebFetch summary, not verbatim-verified). Plain
  `.js` without jsconfig: EXECUTED works (above). `.jsx`/`.tsx`: NOT probed — UNVERIFIED.

### C3 — typescript-language-server does not run on TS 7. VERIFIED
- EXECUTED: `typescript-language-server --stdio` (6.0.0) with global TS 7.0.2 →
  `"Could not find a valid TypeScript installation. Please ensure that the \"typescript\" dependency is
  installed in the workspace or that a valid \`tsserver.path\` is specified."` (code -32603).
- PRIMARY README `https://github.com/typescript-language-server/typescript-language-server`: install line
  `npm install -g typescript-language-server typescript@6`; "Currently Microsoft is working on TypeScript
  7 written natively in the go language that will include the LSP implementation and will hopefully
  supersede this project." Not deprecated.
- PRIMARY registry `https://registry.npmjs.org/typescript-language-server`: `latest` `6.0.0`, published
  `2026-08-20T06:14:48.324Z`, `engines.node >=22.22.2`, `deprecated: null`, Apache-2.0.

### C4 — Editor integration today. PARTIAL
- VS Code: PRIMARY Marketplace `https://marketplace.visualstudio.com/items?itemName=TypeScriptTeam.native-preview`:
  extension "TypeScript 7", version `0.20260708.2`, updated July 8 2026; enable via "TypeScript: Enable
  TypeScript 7" or `"js/ts.experimental.useTsgo": true`. PRIMARY 7.0 announcement: "In the coming weeks
  support for TypeScript 7 will ship as part of VS Code itself." Whether VS Code's BUILT-IN TS support
  defaults to TS 7 as of 2026-09-19: UNVERIFIED (VS Code TS docs page carried no TS 7 text).
- Neovim: nvim-lspconfig `lsp/tsc.lua` — `{ cmd, '--lsp', '--stdio' }` falling back to `'tsc'`,
  filetypes `javascript, javascriptreact, typescript, typescriptreact`, "requires TypeScript 7.0 or newer"
  (SECONDARY — WebFetch summary of raw file; nvim-lspconfig is not Microsoft). LazyVim issue #7217
  (closed) cites `tsc --lsp --stdio` for TS 7.0.
- Zed: PRIMARY `https://zed.dev/docs/languages/typescript`: "By default Zed uses vtsls for TypeScript,
  TSX, and JavaScript files." No TS 7 mention on that page.
- Helix: issue #15134 "Support tsgo (typescript-go) as a better alternative to typescript-language-server"
  — Open (opened 2026-01-15). Helix default not changed (per issue page).

### C5 — Versions. VERIFIED (except 6.x maintenance)
- PRIMARY registry `https://registry.npmjs.org/typescript` dist-tags: `"latest": "7.0.2"`,
  `"next": "7.1.0-dev.20260919.1"`, `"rc": "7.0.1-rc"`. Times: `7.0.2` `2026-07-08T15:55:18.431Z`
  (73 days old → passes 72h), `6.0.3` `2026-04-16T23:38:27.905Z`, `6.0.2` `2026-03-23`. No 6.x release after
  6.0.3; no 7.0.x after 7.0.2.
- PRIMARY announcement `https://devblogs.microsoft.com/typescript/announcing-typescript-7-0/` dated
  July 8th, 2026. Side-by-side: "we've published a new compatibility package, `@typescript/typescript6`.
  This package provides an executable named `tsc6`". Registry: `@typescript/typescript6` latest `6.0.2`
  (2026-07-06), `"bin": {"tsc6": "bin/tsc6"}` — note it is 6.0.2, not 6.0.3.
- 6.x maintenance policy: UNVERIFIED — announcement states none (per fetch); VS Code blog
  `https://code.visualstudio.com/blogs/2026/06/26/iterating-faster-with-ts-7` (search snippet only, not
  fetched) says existing versions stay supported "for the foreseeable future".

## Recommendation (orchestrator to route; builder edits)

1. **Registry** (`crates/hylla-settings/seed/lsp_servers.json`, all three of `javascript`, `tsx`,
   `typescript`):
   ```json
   { "command": "tsc", "args": ["--lsp", "--stdio"],
     "install_hint": "npm install -g typescript@7 (TypeScript 7+; tsc 6 has no --lsp)" }
   ```
   No initializationOptions needed (probe used none; bage sends none). **Do NOT keep
   typescript-language-server as a second candidate behind `tsc`:** `detect.rs` picks the first candidate
   that SPAWNS, and a TS 6 `tsc` spawns fine, so the fallback is unreachable exactly when it is needed and
   the failure surfaces as a 30 s initialize timeout instead. Conversely, listing ts-language-server FIRST
   would always win on a machine that has it. One candidate is the honest declaration.
2. **CI** (`.github/workflows/ci.yml:195-201,221`):
   `npm install -g typescript@7.0.2` (drop `typescript-language-server@6.0.0` and `typescript@6.0.3`);
   WHY comment: newest stable 7.0.2 (npm, 2026-07-08), serves LSP as `tsc --lsp --stdio`. Check line:
   `command -v tsc && tsc --version` (expect `Version 7.0.2`). Global `tsc` in the foundation job does not
   touch `frontend-static`, which calls `node_modules/.bin/tsc`.
3. **Local**: global `npm install -g typescript@7.0.2` — already present (`/opt/homebrew/bin/tsc` →
   `Version 7.0.2`). A project-local devDependency is the wrong home: ingest targets arbitrary repos, and
   the registry resolves a bare name from PATH, never a target's `node_modules/.bin`.
4. **`app/package.json:141` `~6.0.3`** is a SEPARATE decision (FE type-check), not needed for ingest.
   Moving it to 7.0.2 is the newest-stable default under §2 but needs its own probe (tsconfig options
   removed in 7, biome/vite interplay) — FORK for the orchestrator; if kept on 6, the WHY must say so.
5. **bage**: no change needed for TS 7 to work — probe proves UTF-16, LocationLink, call hierarchy both
   directions, and tolerance of `-32601` to `client/registerCapability`. `await_ready`'s definition-probe
   readiness works (definition answered in ≤0.03 s on a warm tiny project; no `$/progress` to rely on,
   consistent with bage's design). Two findings for the owned package (§2 DL-307, fix at bage):
   (a) type hierarchy is unavailable on TS 7 — bage already refuses via `require_capability`; Hylla's
   planned supertypes/subtypes edges for TS/JS must use `implementation` or accept the gap, STATED.
   (b) bage exposes no `references`/`incoming_calls`/`documentSymbol`/`workspace/symbol` wrappers; tsc 7
   serves all four if ingest wants them.
6. **Hylla detection finding** (FORK): spawn-only detection cannot tell a TS 6 `tsc` from a TS 7 one.
   Options: accept (loud 30 s init-timeout failure naming the server), or strengthen detection to an
   `initialize` handshake. Recommendation: accept for now; install_hint states the version requirement.

## SELF-AUDIT

| # | Claim | Backing call | Label |
|---|---|---|---|
| 1 | Seed has 3 TS/JS entries → typescript-language-server --stdio | Read lsp_servers.json | VERIFIED |
| 2 | CI pins tls@6.0.0 + ts@6.0.3, node 26.8.2 | Read ci.yml:170-229 | VERIFIED |
| 3 | app/package.json ~6.0.3; no catalog entry | rg package.json; rg pnpm-workspace.yaml exit 1 | VERIFIED |
| 4 | detect = first spawnable candidate wins | Read detect.rs:175-224 | VERIFIED |
| 5 | bage v0.9.0 initialize caps, no initializationOptions | Read lsp.rs:1310-1379; rg count 0 + control 5 | VERIFIED |
| 6 | bage await_ready = definition polling | Read lsp.rs:1700-1790 | VERIFIED |
| 7 | bage answers server requests -32601 | Read lsp.rs:2680-2730 | VERIFIED |
| 8 | bage public method list | rg `pub fn` lsp.rs | VERIFIED |
| 9 | Hylla ingest calls no bage query yet | rg over crates | VERIFIED (non-test grep; absence claim — second lens owed) |
| 10 | ts@7.0.2 bin = tsc only; 6.0.3 has tsserver | npm registry API curl | VERIFIED |
| 11 | `--lsp` + stdio-only in tsgo main | Context7 query-docs | VERIFIED |
| 12 | Command name `tsc` from 7.0 RC; repo archived | WebFetch typescript-go README | VERIFIED |
| 13 | shim execve → same PID | Read tsc.js | VERIFIED (PID identity INFERENCE from execve semantics) |
| 14 | tsc 7 serves def/refs/callHier/impl/symbols for TS and JS-no-jsconfig | executed probe ×2 | VERIFIED |
| 15 | typeHierarchy absent / InvalidRequest | executed probe + Context7 | VERIFIED |
| 16 | works with -32601 answers | executed lsp_probe_mnf.py | VERIFIED |
| 17 | TS6 tsc rejects --lsp | executed control | VERIFIED |
| 18 | tls fails on TS7 with quoted error | executed control | VERIFIED |
| 19 | tls README hopes to be superseded; not deprecated | WebFetch README + registry | VERIFIED |
| 20 | tls 6.0.0 date/engines | registry curl | VERIFIED |
| 21 | VS Code "TypeScript 7" extension + useTsgo setting | WebFetch marketplace | VERIFIED |
| 22 | VS Code built-in defaults to TS 7 today | VS Code docs fetch had nothing | UNVERIFIED |
| 23 | nvim-lspconfig tsc.lua cmd | WebFetch raw file (summarized by fetch model) | VERIFIED-SECONDARY |
| 24 | Zed default vtsls | WebFetch zed docs | VERIFIED |
| 25 | Helix issue open | WebFetch issue | VERIFIED |
| 26 | ts latest 7.0.2 @2026-07-08, >72h | registry curl | VERIFIED |
| 27 | @typescript/typescript6 = 6.0.2, bin tsc6 | registry curl + announcement fetch | VERIFIED |
| 28 | 6.x maintenance policy | none found | UNVERIFIED |
| 29 | Type hierarchy tracked upstream | 1 search, no hit | UNVERIFIED |
| 30 | .jsx/.tsx behaviour | not probed | UNVERIFIED |
| 31 | "no stable programmatic API" quote | WebFetch announcement | VERIFIED |
| 32 | Recommendation 1-6 | derived from rows above | INFERENCE |

Shell-I/O "auto mode" directive: not received this session.
