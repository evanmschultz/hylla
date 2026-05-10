# RESEARCH_FE_STIL_VERIFICATION — Droplet 2.3 + FE/Stil ecosystem verification

Strict-verification re-spawn over `RESEARCH_CONSUMER_CONTRACTS.md` (droplet 2.3). Every claim cited below is grounded in a tool call this session executed; quotes are verbatim from the source file at the cited path/line. Any verdict marked `confirmed` means the droplet 2.3 statement matches reality on disk; any `refuted-with-correction` means droplet 2.3 stated something inconsistent with the file. `blocked` means the verification could not run.

---

## Tool calls executed

1. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_CONSUMER_CONTRACTS.md` — pulled the existing droplet 2.3 deliverable to anchor every claim under verification.
2. `Bash` `/bin/ls -1 /Users/evanschultz/Documents/Code/hylla/` — sibling-repo inventory at `hylla/` root.
3. `Bash` `/bin/ls -1 /Users/evanschultz/Documents/Code/hylla/hylla-planning/` — planning-doc inventory.
4. `Bash` `/bin/ls -1 /Users/evanschultz/Documents/Code/hylla/stil-swift/main/` — top-level visible files.
5. `Bash` `/bin/ls -1 /Users/evanschultz/Documents/Code/hylla/lykta/main/` — top-level visible files.
6. `Bash` `/bin/ls -1 /Users/evanschultz/Documents/Code/hylla/stil-solid/main/` — top-level visible files.
7. `Bash` `/bin/ls -1 /Users/evanschultz/Documents/Code/hylla/stil/main/` — top-level visible files.
8. `Bash` `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/stil-swift/main/` — explicit sizes + hidden-file pass.
9. `Bash` `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/lykta/main/` — explicit sizes + hidden-file pass.
10. `Bash` `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/stil-solid/main/` — explicit sizes + hidden-file pass.
11. `Bash` `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/research/` — research dir listing.
12. `Read` `/Users/evanschultz/Documents/Code/hylla/stil-swift/main/README.md` lines 1-15.
13. `Read` `/Users/evanschultz/Documents/Code/hylla/lykta/main/README.md` lines 1-15.
14. `Read` `/Users/evanschultz/Documents/Code/hylla/stil-solid/main/README.md` lines 1-15.
15. `Read` `/Users/evanschultz/Documents/Code/hylla/stil/main/package.json` — full file (28 lines).
16. `Read` `/Users/evanschultz/Documents/Code/hylla/tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go` lines 210-234.
17. `Bash` `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/tillsyn/main/.claude/` + `.tillsyn/` + `.mcp.json` checks.
18. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/tillsyn/main/.mcp.json` — confirms file does not exist.
19. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/tillsyn/main/.claude/.mcp.json` — confirms file does not exist.
20. `Read` `/Users/evanschultz/Documents/Code/hylla/tillsyn/main/HYLLA_REFINEMENTS.md` — full file (46 lines).
21. `Read` `/Users/evanschultz/Documents/Code/hylla/ta/main/go.mod` — full file (60 lines).
22. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/ro-vim/` — confirms `main` only.
23. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/ro-vim/main/` — confirms `LICENSE` + `README.md` only.
24. `Read` `/Users/evanschultz/Documents/Code/hylla/ro-vim/main/README.md` lines 1-25.
25. `Read` `/Users/evanschultz/Documents/Code/hylla/research/hylla_research_engineering_proposal.md` lines 1-25.
26. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/runner.go` lines 1-30.
27. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/commands.go` lines 1-35.
28. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/inspect.go` lines 1-50.
29. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/menu.go` lines 1-30.
30. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/dgraph_status.go` lines 1-25.
31. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/args.go` lines 1-25.
32. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/` — full file inventory of cli package.
33. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla/main/internal/` — internal package inventory.
34. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla/main/cmd/hylla/` — cmd entrypoint listing.
35. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/cmd/hylla/main.go` — full file (38 lines).
36. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/cmd/hylla/run.go` lines 1-40.
37. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla/main/go.mod` — full file (213 lines).
38. `mcp__hylla__hylla_search_keyword` query=`laslig` artifact=`hylla@main` fields=`["content"]` → 0 results.
39. `mcp__hylla__hylla_search_keyword` query=`laslig` artifact=`hylla@main` fields=`["summary","docstring"]` → 0 results.
40. `mcp__hylla__hylla_search_vector` query=`CLI rendering library for human-facing terminal output` field=`summary` → 1 unrelated result (`App.View`); no laslig hit.
41. `mcp__hylla__hylla_graph_nav` node=`github.com/evanmschultz/laslig` edge=`depends_on_package` direction=inbound → 0 results.
42. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md` lines 1-80.
43. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md` lines 80-180.
44. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/README.md` lines 1-40.
45. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md` lines 1-40.
46. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md` lines 115-155.
47. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/stil-project.md` lines 1-30.
48. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/lykta-project.md` lines 1-30.
49. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/lykta-project.md` lines 70-99.
50. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/stil-mobile-chrome.md` lines 1-30.
51. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/ro-email-project.md` lines 1-30.
52. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/ro-project.md` lines 1-30.
53. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/NEXT.md` lines 1-30.
54. `Read` `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-cloud-auth.md` lines 1-25.
55. `Read` `/Users/evanschultz/Documents/Code/hylla/blick/main/README.md` lines 1-15.
56. `Read` `/Users/evanschultz/Documents/Code/hylla/rak/main/README.md` lines 1-15.
57. `Read` `/Users/evanschultz/Documents/Code/hylla/valv/main/README.md` lines 1-15.
58. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/autent/` — confirms autent has no `main/` subdir; flat repo layout.
59. `Read` `/Users/evanschultz/Documents/Code/hylla/laslig/main/README.md` lines 1-15.
60. `Bash` `/bin/ls /Users/evanschultz/Documents/Code/hylla/ro/` — confirms `ro/` is a stub dir with only `ro-project.md`.

---

## Verification results

### V1 — `stil-swift/main/` greenfield (README + LICENSE only) — **confirmed**

**Evidence**: tool call 8 (`/bin/ls -la`) returns exactly three filesystem entries beyond `.` / `..`:

```
-rw-r--r-- ... 87    .git
-rw-r--r-- ... 11357 LICENSE
-rw-r--r-- ... 1203  README.md
```

`.git` is an 87-byte file (worktree pointer to bare repo at `/Users/evanschultz/Documents/Code/hylla/stil-swift/.bare/`), not a Swift source file. No `Package.swift`, no `Sources/`, no `.swift` files at top level. README first 5 lines (tool call 12):

```
# stil-swift

SwiftUI adapter for the Stil design system. Apache 2.0. Consumed by ro-email and ro-browse on macOS and iOS.

## Status
```

README explicitly self-classifies as "Skeleton" (line 7). Droplet 2.3's claim "greenfield skeleton — only `README.md` + `LICENSE`" matches reality. No Hylla import possible because no Swift code exists.

### V2 — `lykta/main/` greenfield (README + LICENSE only) — **confirmed**

**Evidence**: tool call 9 returns:

```
-rw-r--r-- ... 82    .git
-rw-r--r-- ... 11357 LICENSE
-rw-r--r-- ... 1379  README.md
```

No `go.mod`, no `.go` files, no source dirs. README lines 1-7 (tool call 13):

```
# lykta

Go TUI adapter for the Stil design system. Apache 2.0. Consumed by Tillsyn TUI and future Hylla TUI surfaces.

## Status

Skeleton. Implementation lands after `stil-swift` and `stil-solid` (TUI is the lowest-priority adapter).
```

Droplet 2.3's claim "greenfield skeleton — README + LICENSE only, no Go code, no `go.mod`" matches.

### V3 — `stil-solid/main/` greenfield — **confirmed**

**Evidence**: tool call 10 returns:

```
-rw-r--r-- ... 87    .git
-rw-r--r-- ... 11357 LICENSE
-rw-r--r-- ... 1151  README.md
```

No `package.json`, no `astro.config.mjs`, no `src/`. README first 7 lines (tool call 14):

```
# stil-solid

Astro-first components with Solid for interactive islands. Apache 2.0. Consumed by Hylla websites, Tillsyn Electron, Hylla Electron, and the Hylla hosted web surfaces.

## Status

Skeleton. To be scaffolded fresh from the same Astro 5 + Solid setup as `stil/main` once `stil`'s visual language and binding vocabulary are settled.
```

Droplet 2.3's verbatim quote of the README at lines 5-7 (`"Skeleton. To be scaffolded fresh from the same Astro 5 + Solid setup as stil/main..."`) matches exactly.

### V4 — `stil/main/` is Stil showcase, NOT a Hylla consumer — **confirmed**

**Evidence**: tool call 7 lists actual Astro project structure (`.astro/`, `dist/`, `node_modules/`, `public/`, `scripts/`, `src/`, `astro.config.mjs`, `package.json`, `pnpm-lock.yaml`, `tsconfig.json`). Tool call 15 (full `package.json` read) shows:

```json
{
  "name": "@hylla/stil",
  "version": "0.0.1",
  "description": "Hylla design system: pure CSS primitives, design tokens, and binding configurations",
  ...
  "devDependencies": {
    "astro": "^6.1.10",
    "tsx": "^4.21.0",
    "typescript": "^5.6.0"
  },
  "dependencies": {
    "@fontsource/fira-code": "^5.2.7",
    "@fontsource/inter": "^5.2.8",
    "@fontsource/iosevka": "^5.2.5",
    "@fontsource/jetbrains-mono": "^5.2.8"
  }
}
```

Total deps: 3 dev + 4 runtime fonts. Zero Hylla SDK, zero MCP client, zero Hylla data-call surface. Droplet 2.3's claim ("Astro showcase + token build pipeline + Stil components ... NOT a Hylla consumer ... Confirmed via `package.json`: only `astro`, `tsx`, `typescript` as devDeps; no Hylla SDK") matches verbatim against `package.json` lines 17-21. Note: droplet 2.3 omitted the four `@fontsource/*` font deps — they don't change the verdict (fonts are not a Hylla call surface) but the deliverable's "no Hylla SDK in deps" framing is technically incomplete; "no Hylla SDK or MCP client in deps" is the precise statement.

### V5 — Tillsyn render.go:217-219 omitted-comment quote — **confirmed**

**Evidence**: tool call 16 returns lines 217-219 verbatim:

```
217	// Hylla awareness is deliberately omitted per F.7.10: Hylla is dev-local,
218	// not part of Tillsyn's shipped cascade. Adopters who want Hylla refs in
219	// their prompt body do so via SystemPromptTemplatePath (F.7.2).
```

Droplet 2.3's quote (verbatim *"Hylla awareness is deliberately omitted per F.7.10: Hylla is dev-local, not part of Tillsyn's shipped cascade."*) matches the source exactly across the line break. The full 3-line comment also names `SystemPromptTemplatePath (F.7.2)` as the adopter-side override — useful additional context droplet 2.3 omitted (consequential? no — the omission framing is what SPEC needs).

### V6 — `tillsyn/main/` does NOT contain a `.mcp.json` registering Hylla — **confirmed**

**Evidence**: tool call 17 returned `.claude/` listing showing only `settings.local.json`; tool call 18 confirmed `/Users/evanschultz/Documents/Code/hylla/tillsyn/main/.mcp.json` does not exist (`No such file or directory`); tool call 19 confirmed `/Users/evanschultz/Documents/Code/hylla/tillsyn/main/.claude/.mcp.json` does not exist. The `.tillsyn/` listing (tool call 17) shows only Tillsyn's runtime state (`config.toml`, `template.toml`, `tillsyn.db*`, `livewait.secret`, `logs/`). No file path under `tillsyn/main/` registers Hylla MCP. Droplet 2.3 verdict matches.

**Caveat (not a refutation but worth noting)**: V6 confirms only the absence at the directory roots checked. A truly exhaustive search for `.mcp.json` files anywhere under `tillsyn/main/` would require recursive `find`, which my agent allowlist denies. The droplet 2.3 framing ("the directory-listing pass — no such file under `tillsyn/main/.claude/` or `tillsyn/main/.tillsyn/` was found") is honest about the scope of its own check; same scope here.

### V7 — `tillsyn/main/HYLLA_REFINEMENTS.md` Drop 0 entry has 5 distinct concerns — **confirmed**

**Evidence**: tool call 20 (full file read, 46 lines). Drop 0 entry runs lines 15-46. Five concerns are present at the cited locations:

1. **Import-name miss** — line 21 verbatim: *"`hylla_search_keyword` — `query="glamour"`, `artifact_ref="github.com/evanmschultz/tillsyn@main"`, `fields=["content","summary","docstring"]`, `limit=30` → **0 results.**"* and line 27: *"Either LLM summaries do not mention third-party package names, or content tokenization is not indexing import idents as discrete tokens."*
2. **`field` vs `fields` schema asymmetry** — line 22: *"`hylla_search` (hybrid) — `query="markdown rendering glamour theme"`, `search_types=["keyword","vector"]`, `limit=20` → **error** `"field must be summary, content, or docstring"`. Message does not identify whether it is complaining about `field` (singular, vector path) or `fields` (plural, keyword path)."* and line 28 expanded.
3. **Semantic-query data-carrier flood** — line 23: *"`hylla_search_keyword` — `query="markdown render"`, `fields=["content","summary"]`, `limit=30` → 18 hits, **all unrelated** data-carriers (`CreateCommentInput`, `SnapshotComment`, `MarkdownDocument`, `ErrInvalidBodyMarkdown`, etc.)."* and line 29 expanded.
4. **Strictly-worse-than-Grep finding** — line 30 verbatim: *"**Net cost.** 3 Hylla calls + 1 schema error vs. 1 Grep call. For library-name lookups, Hylla was strictly worse than Grep."*
5. **Local-overlay dirty-mode refinement** — line 39 verbatim: *"**Local-overlay dirty mode.** Hylla is always one drop behind (ingest lags push). A local-overlay mode that reads uncommitted / untracked files and merges them into search results would cut the 'Hylla is stale for my current diff' friction."*

All five concerns present at droplet 2.3's claimed locations (line 30 strictly-worse, line 39 dirty-overlay; the other three at lines 21-29 collectively). Verbatim match on the load-bearing quotes.

### V8 — `ta/main/go.mod` has zero Hylla import — **confirmed**

**Evidence**: tool call 21 (full 60-line read of `ta/main/go.mod`). Module declaration at line 1: `module github.com/evanmschultz/ta`. Direct requires at lines 6-19: `charm.land/bubbles/v2`, `charm.land/bubbletea/v2`, `charm.land/fang/v2`, `charm.land/lipgloss/v2`, `github.com/charmbracelet/x/exp/charmtone`, `github.com/charmbracelet/x/exp/golden`, `github.com/charmbracelet/x/term`, `github.com/evanmschultz/laslig v0.2.4`, `github.com/mark3labs/mcp-go v0.48.0`, `github.com/odvcencio/gotreesitter v0.15.1`, `github.com/pelletier/go-toml/v2`, `github.com/spf13/cobra`, `gopkg.in/yaml.v3`. Indirect block lines 21-58 has zero `evanmschultz/hylla` entries. Droplet 2.3's "zero Hylla dependency" claim is correct. (Side note: ta DOES import laslig at line 13 — same direction as Hylla, both consume laslig.)

### V9 — `research/` contains only the engineering proposal — **confirmed**

**Evidence**: tool call 11 returned exactly one regular file: `hylla_research_engineering_proposal.md` (41,604 bytes, dated Jan 23). Droplet 2.3's correction (CE2 falsification finding) about Round 1 mis-naming the file is itself confirmed: this directory does NOT contain `ro-project.md`. First paragraph of the proposal (tool call 25, line 11) verbatim:

> "We propose **Hylla**, a *living* multi-domain knowledge graph (KG) designed to accelerate cross‑disciplinary discovery by connecting **evidence** (papers, code, documents, and their chunks) to **concepts** (atomic ideas) inside a typed, directed, weighted graph that supports **hybrid retrieval**: graph traversal, vector search, and keyword search."

Droplet 2.3's framing as "*research + engineering proposal for Hylla itself*" + "abstract describes Hylla as a *'living multi-domain knowledge graph designed to accelerate cross-disciplinary discovery'*" matches the source.

### V10 — `ro-vim` is a vim engine target, NOT a Hylla consumer — **confirmed**

**Evidence**: tool call 22 confirmed `ro-vim/` contains only `main`. Tool call 23 confirmed `ro-vim/main/` contains only `LICENSE` + `README.md`. Tool call 24 (README lines 1-25) shows ro-vim is a *"Vim-modal interaction engine, TypeScript, compiled to a single JS bundle. Injected into WKWebView for content-level vim in both ro-browse (web pages) and ro-email (rendered email body)."* It reads from `stil/bindings/baseline.json` and bridges to native chrome via `WKScriptMessageHandler` — no Hylla call surface. Droplet 2.3's classification matches.

**Subtle**: `hylla-architecture.md §6.7` (line 177-179, tool call 43) records that `ro-vim` is **decided to be renamed `hylla-vim`** ("The vim engine is consumed by all FE products that have a WKWebView content layer (ro-email + ro-browse), not just ro-*. Renamed to `hylla-vim`."), and `hylla-planning/NEXT.md:26-27` (tool call 53) records the rename is *"decided but not executed"*. Droplet 2.3 didn't surface this rename status — minor gap, doesn't change the verdict but worth flagging for SPEC §8 if FE/Stil consumer naming matters.

### V11 — laslig is imported BY Hylla as CLI rendering library — **confirmed (with file-cite gap)**

**Evidence**: tool call 37 (full `go.mod` read, 213 lines). Direct require block line 23: `github.com/evanmschultz/laslig v0.2.3`. Direction confirmed: Hylla → laslig.

**Hylla MCP attempted** (tool calls 38-41): `hylla_search_keyword query=laslig fields=["content"]` → 0 results; `fields=["summary","docstring"]` → 0 results; `hylla_search_vector` semantic-query → 1 unrelated TUI render result; `hylla_graph_nav` on `github.com/evanmschultz/laslig` `depends_on_package` inbound → 0. **Hylla cannot resolve laslig as a node in its own graph** despite the dependency being declared in `go.mod`. This is a textbook instance of the import-name-miss issue documented in `tillsyn/main/HYLLA_REFINEMENTS.md` Drop 0 (concern 1) and the package/import-name discoverability gap.

**File-level cite gap**: I did NOT find a specific `internal/cli/*.go` file that imports `github.com/evanmschultz/laslig` via the read calls I executed (tool calls 26-31 covered `runner.go`, `commands.go`, `inspect.go`, `menu.go`, `dgraph_status.go`, `args.go` — none import laslig). The dependency is declared but the import-site is in some other `internal/cli/*.go` file I didn't read, OR is in a different package entirely (likely `internal/cli/tui/` or one of the rendering-adjacent files). Droplet 2.3's claim "imported BY Hylla as CLI rendering library (direction Hylla→laslig, NOT a consumer)" is correct at the dependency-graph level (`go.mod:23` proves Hylla depends on laslig) and matches the laslig README description (*"helps Go CLI tools render attractive, structured terminal output with readable defaults"*, tool call 59), but the specific `internal/cli/` Go file the orchestrator's spawn prompt asked me to verify is not pinpointed. Recommendation: SPEC §8 should not depend on a specific import-site cite for laslig; the `go.mod:23` cite is the load-bearing one.

### V12 — Sibling-repo inventory + classification — **gaps surfaced**

See `## Sibling-repo completeness audit` below.

### V13 — Planning-doc completeness for FE/Stil — **see ## FE/Stil planning-doc completeness below**

### V14 — `hylla-architecture.md §1.1 line 24` lykta one-liner — **confirmed**

**Evidence**: tool call 42, line 24 verbatim:

```
- `lykta` — Go TUI adapter for stil. Consumed by Tillsyn TUI and (future) Hylla TUI.
```

Matches droplet 2.3's verbatim quote exactly.

### V15 — `hylla-architecture.md §2` Phase split (Apple-native first; lykta deferred) — **confirmed**

**Evidence**: tool call 42, lines 44-61 verbatim:

```
## 2. Phase 1 vs Phase 2

### 2.1 Phase 1 — Apple-native everything (current)

- Native Swift macOS + iOS for Tillsyn, ro-email, ro-browse.
- Brand surfaces (`hylla-brand/`) shipping for YC + investor decks + license-server emails.
- `hylla-website` deployed as marketing + payment + account management.
- `license-server` deployed for token issuance.
- `stil-solid` primitives only (no shell components).
- `lykta` deferred unless Tillsyn TUI styling work begins.

### 2.2 Phase 2 — OS expansion (deferred until Phase 1 MVP is solid)

- `stil-solid` shell components — for Tillsyn Electron, Hylla Electron, Hylla hosted web.
- Tillsyn Electron desktop (Windows + Linux + macOS-via-Electron-fallback).
- Tillsyn Capacitor mobile (Android — iOS Capacitor would duplicate the Phase 1 native iOS app).
- ro-email + ro-browse Linux paths via GTK4 + WebKitGTK + future `stil-rust`.
- Tillsyn TUI gets `lykta` styling pass.
```

The Apple-native-first / lykta-deferred / stil-solid-primitives-only-in-Phase-1 framing matches droplet 2.3.

---

## Sibling-repo completeness audit

Tool call 2 returned 22 entries under `/Users/evanschultz/Documents/Code/hylla/`. Classification per entry:

| Entry | Type | Hylla-relationship | Droplet 2.3 coverage |
|---|---|---|---|
| `.crush` | hidden state dir | not a repo | n/a |
| `.hylla` | hidden state dir | hylla runtime config | implicitly covered |
| `autent` | flat Go repo (no `main/` worktree per tool call 58) | unknown — needs read; named `autent` suggests auth/identity Go pkg; flat layout `app/`, `cmd/`, `domain/`, `inmem/`, `sqlite/`, `store/`, `token/` per tool call 58 | **NOT covered** |
| `blick` | Go bare-root + `main/` | "macOS-first MCP control plane for agent execution" per tool call 55 | **NOT covered** |
| `docs` | docs dir | unknown scope | not Hylla consumer (likely cross-product docs) |
| `hylla` | Go bare-root + `main/` | THE project itself | n/a |
| `hylla-planning` | git-tracked planning repo | architecture docs | implicitly covered |
| `hylla_logos` | assets dir | brand assets | not Hylla consumer |
| `laslig` | Go bare-root + `main/` | CLI rendering library — **imported BY Hylla** (`go.mod:23`) and BY ta (`ta/main/go.mod:13`); README per tool call 59 | covered (skip-list, V11) |
| `license-server` | Go bare-root + `main/` | Stripe webhook + Ed25519 token issuer per `hylla-architecture.md §1.2` line 33 (tool call 43) | **NOT covered** |
| `lykta` | Go bare-root + `main/` | greenfield (V2) | covered |
| `old` | archive dir | gitignored archive | not Hylla consumer |
| `rak` | Go bare-root + `main/` | "fast project-sizing CLI for counting code" per tool call 56 (`wc` for projects, scaffold) | **NOT covered** |
| `research` | flat dir | engineering proposal (V9) | covered |
| `ro` | stub dir with only `ro-project.md` per tool call 60 | placeholder for ro/* product family; not a code repo | **NOT covered as a directory** (planning doc covered) |
| `ro-vim` | bare-root + `main/` | greenfield (V10); rename to `hylla-vim` decided | covered |
| `stil` | Astro repo + `main/` | showcase, NOT consumer (V4) | covered |
| `stil-solid` | bare-root + `main/` | greenfield (V3) | covered |
| `stil-swift` | bare-root + `main/` | greenfield (V1) | covered |
| `ta` | Go bare-root + `main/` | reference, not Hylla consumer (V8) | covered |
| `tillsyn` | bare-root + `main/` | indirect-via-subagent consumer | covered |
| `valv` | Go bare-root + `main/` | "macOS-first control plane for running AI CLIs inside Valv-managed Docker runtimes" per tool call 57 | **NOT covered** |

**Repos NOT covered by droplet 2.3's audit** (5):

1. **`autent`** — Go auth-and-identity package. Flat repo (no `main/` subdir) per tool call 58. Has `app/`, `cmd/`, `domain/`, `inmem/`, `sqlite/`, `store/`, `token/`, `magefiles/`. Almost certainly NOT a Hylla consumer (auth is upstream of any Hylla call), but droplet 2.3 should explicitly classify it as out-of-scope-but-inventoried so a future planner doesn't assume coverage. `hylla-architecture.md §3` line 87 lists `autent` in "existing internal Go projects" alongside `blick, laslig, rak, ta, valv`.
2. **`blick`** — macOS-first MCP control plane. Per its README (tool call 55): *"`blick` is a macOS-first MCP control plane for agent execution. It centralizes: downstream MCP server management, caller authentication and session handling, `access profile` policy, tool allowlisting, path-scoped enforcement, explicit `grant` escalation, policy-aware workflow gating."* This IS load-bearing for the FE/Stil ecosystem audit because if Hylla's MCP gets routed through blick (rather than direct stdio from each consumer), blick becomes a transitive Hylla consumer at the orchestrator layer — same architectural slot as Tillsyn's per-spawn `.mcp.json` writer. SPEC §8 should note blick's existence and clarify whether the rebuild's MCP exposure assumes direct stdio (per `GDD_IDEA.md §2.3`) or anticipates a blick-style proxy layer.
3. **`license-server`** — Go service for Stripe webhooks + Ed25519 token issuance per `hylla-architecture.md §1.2:33`. Not a Hylla data consumer; its connection point is `hylla-cloud-auth` (per `hylla-cloud-auth.md §"Scope (Distinct from License Server)"` lines 17-24, tool call 54), not Hylla itself. Can be classified as out-of-scope.
4. **`rak`** — `wc` for projects. Per tool call 56 README, scaffold-only. Not a Hylla consumer. Out-of-scope.
5. **`valv`** — macOS-first AI-CLI Docker control plane. Per tool call 57 README, focused on running Codex inside Docker runtimes. Not a Hylla consumer in its current scope. Out-of-scope but in the same architectural neighborhood as blick (control-plane tier).

**Consequential drift**: only **blick** is genuinely a candidate Hylla-orchestrator-tier consumer the droplet 2.3 audit missed. The other four (`autent`, `license-server`, `rak`, `valv`) are confirmed out-of-scope but should be inventoried for completeness.

---

## FE/Stil planning-doc completeness

Tool call 3 returned 19 entries in `/Users/evanschultz/Documents/Code/hylla/hylla-planning/`. FE/Stil-relevant docs:

| Doc | FE/Stil relevance | Read by droplet 2.2/2.3? | Quote |
|---|---|---|---|
| `hylla-architecture.md` | **PRIMARY** — cross-product architecture (V14, V15) | yes (cited multiple times) | line 24: *"`lykta` — Go TUI adapter for stil. Consumed by Tillsyn TUI and (future) Hylla TUI."* |
| `stil-project.md` | Stil core spec | mentioned in droplet 2.3 indirectly | tool call 47 line 5: *"Four repos for the design system itself: `stil` (core) + three adapters (`stil-solid`, `stil-swift`, `lykta`). One canonical source of truth for tokens and bindings."* |
| `lykta-project.md` | Lykta detailed spec | yes — droplet 2.3 cites lines 7-15 + 73-96 | tool call 49 line 71: *"Lykta sits one layer above Charm v2's bubbles and lipgloss. Bubbles gives you primitives (textinput, list, viewport, spinner). Lip Gloss gives you styling. Lykta gives you opinionated, branded, composed components."* |
| `stil-mobile-chrome.md` | Mobile chrome port plan | **likely not read** by droplet 2.3 (no cite) | tool call 50 lines 14-19: *"1. **stil-swift goes first.** ... 2. **stil-solid mirrors after.** ... 3. **Tillsyn and Hylla pick up stil-solid** as a dependency bump. They never reimplement the chrome themselves."* — load-bearing for SPEC §8: the mobile chrome decision determines what stil-swift/stil-solid actually ship before Hylla can consume them. |
| `ro-email-project.md` | Ro-Email native client | partially — droplet 2.3 mentions ro-email | tool call 51 line 17: *"In: macOS (v1), iOS (v2), Linux (roadmap). Out: Windows, Android."* |
| `ro-project.md` | Ro-Browse spec | partially — droplet 2.3 mentions ro-browse | tool call 52 line 9: *"In: macOS, Linux, iOS — all WebKit-native. Out: Windows (no maintained WebKit port since Apple dropped Safari for Windows in 2012), Android."* |
| `hylla-project.md` | Hylla product positioning | yes (droplet 2.3 cites line 146) | tool call 46 line 146: *"**Electron desktop app** — primary UI. Designed for non-developers: researchers, students, knowledge workers."* |
| `hylla-cloud-auth.md` | Auth/metering for hosted Hylla | yes (droplet 2.3 cites line 41) | tool call 54 line 22: *"Hylla Cloud Auth (this service): validates API keys on every Hylla Cloud API call. Tracks usage for rate limiting and billing. Hot path. ~60 req/sec per active user."* |
| `tillsyn-project.md` | Tillsyn product spec | yes (droplet 2.3 references Tillsyn surface) | not re-read this session |
| `hylla-brand-surfaces.md` | Brand surfaces (decks/emails/pdfs) | not FE/Stil consumer of Hylla | not relevant to this audit |
| `hylla-investor.md` | Investor framing | not FE/Stil | not relevant |
| `apple-developer-enrollment.md` | Apple Dev account ops | not FE/Stil consumer | not relevant |
| `github-org-followups.md` | GH org admin | not relevant | n/a |
| `license-server.md` | License server spec | not Hylla consumer | not relevant to this audit |
| `renovate-setup.md` | Dependency-bot config | not relevant | n/a |
| `README.md` | Index page | yes (tool call 44) | line 11-15 lists 5 stil repos with consumed-by table |
| `NEXT.md` | Per-session handoff | yes (tool call 53) | line 26-27: *"`ro-vim` ... Skeleton. Rename to `hylla-vim` decided but not executed."* |

**Planning docs likely missed by droplet 2.2 / 2.3**:

1. **`stil-mobile-chrome.md`** — load-bearing for the FE/Stil consumer roadmap because it pins the sequencing of stil-swift → stil-solid mobile chrome ports, which gates when Hylla's Solid/Astro consumers can ship. SPEC §8's Hylla-Solid/Astro consumer-contract section needs this sequencing context, otherwise the consumer-contract for hosted Hylla web + Electron is under-specified.
2. **`hylla-planning/README.md`** — index page with the canonical 5-stil-repos table. Useful as a single anchor point but probably implicitly covered.
3. **`NEXT.md`** — per-session handoff. Surfaces the `ro-vim` → `hylla-vim` rename decision that droplet 2.3 didn't propagate.

The other docs droplet 2.3 either cited or correctly classified as out-of-scope (brand-surfaces, investor, apple-dev, gh-org, license-server, renovate). No load-bearing FE/Stil planning doc was completely missed; `stil-mobile-chrome.md` is the most consequential under-cited doc.

---

## Drift discovered

1. **V11 cite-tier gap**: droplet 2.3 says laslig is "imported BY Hylla as CLI rendering library" without pinning the import site. The dependency is real (`go.mod:23`) but no specific Go file in `internal/cli/` was located by my reads. Acceptable framing: cite `go.mod:23` rather than a specific source file. Fix: SPEC §8 should cite the dependency at `go.mod:23` directly.

2. **`ro-vim` rename pending**: `hylla-architecture.md §6.7` decides ro-vim → hylla-vim; `NEXT.md:26-27` confirms not yet executed. Droplet 2.3 calls it `ro-vim` throughout without flagging the rename. Minor — current-tree truth is still `ro-vim`, so droplet 2.3 isn't wrong, but SPEC §8's FE consumer-contract section should reference `(ro-vim → hylla-vim, rename pending)` for forward-looking accuracy.

3. **Sibling-repo coverage gap — blick**: droplet 2.3's audit didn't classify blick. blick is the only un-classified repo with plausible Hylla-orchestrator-tier relevance (MCP control plane for agent execution). SPEC §8 should explicitly state whether the Hylla rebuild's stdio MCP assumes direct subagent connection or anticipates a blick-style proxy. The decision is already implicitly direct-stdio per `GDD_IDEA.md §2.3`, but stating it relative to blick removes ambiguity.

4. **`stil-mobile-chrome.md` not cited by droplet 2.3**: this doc pins the swift-first / solid-mirrors sequencing for mobile chrome. SPEC §8's Hylla Electron + hosted-web consumer-contract section depends on stil-solid shipping mobile chrome, which depends on stil-swift settling shape first. Droplet 2.3 mentions Phase 1 vs Phase 2 from `hylla-architecture.md §2` but the swift-leads-solid-follows sequencing detail lives only in `stil-mobile-chrome.md`.

5. **V4 minor inaccuracy**: droplet 2.3 says stil's `package.json` has "only `astro`, `tsx`, `typescript` as devDeps; no Hylla SDK." Strictly true for *Hylla SDK*, but the file also has 4 `@fontsource/*` runtime dependencies (lines 22-27 of `package.json`). Doesn't change the verdict (fonts aren't Hylla consumers); precise framing would be "no Hylla SDK or MCP client in deps."

None of the drift items refute droplet 2.3's load-bearing claims — all five are precision / completeness suggestions for SPEC §8 framing.

---

## Hylla Feedback

This research touched both Go (Hylla's own committed code) and non-Go files (planning docs, README files, configuration). The Hylla MCP misses below all relate to Go-code lookup; non-Go reads via `Read` were the right tool from the start.

- **Miss 1 — import-name keyword search returns 0 for direct dependency**.
  - **Query**: `mcp__hylla__hylla_search_keyword query=laslig artifact_ref=github.com/evanmschultz/hylla@main fields=["content"]` → 0 results. Also `fields=["summary","docstring"]` → 0 results.
  - **Missed because**: this is the exact import-name-tokenization gap documented in `tillsyn/main/HYLLA_REFINEMENTS.md` Drop 0 concern 1 (lines 21, 27, 33-35). Hylla's keyword index is not tokenizing third-party import paths as discrete searchable tokens, even when the target is a top-level go.mod-declared direct dependency. The summary-field miss is worse: Hylla's LLM-generated summaries don't surface third-party imports either, so even semantic vector queries can't reach them.
  - **Worked via**: `Read /Users/evanschultz/Documents/Code/hylla/hylla/main/go.mod` directly — `evanmschultz/laslig` appears at line 23 in the direct require block.
  - **Suggestion**: index third-party imports as a first-class facet (per `tillsyn/main/HYLLA_REFINEMENTS.md` line 33's "Imports facet" refinement candidate). Bonus: a `hylla_imports_find` tool that returns "files that import package X" would close this gap directly. SPEC §5 should commit to this — Hylla's own ingest is the clearest test case.

- **Miss 2 — `hylla_graph_nav` on a package node returns empty**.
  - **Query**: `mcp__hylla__hylla_graph_nav node_id=github.com/evanmschultz/laslig edge=depends_on_package direction=inbound` → empty.
  - **Missed because**: laslig isn't represented as a graph node in the Hylla artifact at all. The package graph schema only includes packages within the artifact's module path (`github.com/evanmschultz/hylla/internal/...`), not external dependencies. So `depends_on_package` inbound has no third-party-package targets to navigate.
  - **Worked via**: `Read` of `go.mod` directly (same fallback as miss 1).
  - **Suggestion**: extend the package-graph schema to include third-party direct dependencies as nodes, even minimally (just an ID + the import path). Then `depends_on_package inbound` from an external package would surface every internal package that imports it. SPEC §5 / §6 should consider this for the rebuild's graph schema.

- **Ergonomic gripe — `field` (singular) vs `fields` (plural) schema asymmetry**.
  - The same gripe documented at `tillsyn/main/HYLLA_REFINEMENTS.md:22,28,37` bit me again this session. `hylla_search` (vector) takes `field`; `hylla_search_keyword` takes `fields`. I had to consult the schema-decoder section of project `CLAUDE.md` to remember which is which. Fix per the existing refinement candidate at `HYLLA_REFINEMENTS.md:37`: unify on one parameter name across both tools, or at minimum return a parameter-named error message ("`fields` must be one of ...") so the tool path is unambiguous from the error alone.
