# Queued external research — three developer questions

Access date for every source below: **2026-09-15**. Sources labelled PRIMARY (the author's own
repo/gist, the vendor's own docs) or SECONDARY. No claim here rests on recollection.

**Retrieval caveat, stated once.** `WebFetch` returns a small model's rendering of a page, not raw
bytes. Where a quote below is marked `[verbatim-bytes]` it came from `curl` of a raw file or from
`Read` of a persisted full-page capture, and is exact. Where marked `[via WebFetch]` the wording is
as the fetch tool reported it and should be treated as high-confidence but not byte-exact.

---

## 1. Matt Pocock's tool that captures everything sent through the LLM API

**VERDICT: VERIFIED — the tool is `agent-proxy`, published as a public GitHub Gist, not a package.**

- **Name:** `agent-proxy`
- **URL (PRIMARY):** https://gist.github.com/mattpocock/5b3d76ea21f5f698aefded47a9cea3b1
- **Owner:** `mattpocock`. **Created:** `2026-07-07T11:51:08Z`. **Updated:** `2026-09-13T06:56:20Z`
  (GitHub Gists API, https://api.github.com/gists/5b3d76ea21f5f698aefded47a9cea3b1) `[via WebFetch]`
- **Files:** `README.md` (1,034 bytes), `proxy.mjs` (13,099 bytes) `[via WebFetch]`

**Verbatim README** `[verbatim-bytes]`, from
`curl -sL https://gist.githubusercontent.com/mattpocock/5b3d76ea21f5f698aefded47a9cea3b1/raw/README.md`:

> "# agent-proxy — see the bloat in Claude Code's requests
>
> A zero-dependency logging proxy that sits between Claude Code and the Anthropic
> API. It forwards every request untouched, streams the reply straight back (so the
> CLI is unaffected), and writes a readable Markdown document for each request —
> led by a **ranked table of what is eating your context**."

Mechanism, verbatim:

> "```bash
> node proxy.mjs
> ```
>
> Then point Claude Code at it in another terminal:
>
> ```bash
> ANTHROPIC_BASE_URL=http://localhost:8787 claude
> ```"

What it captures, verbatim:

> "Open the `.md` file to read the entire request — every tool schema, the system
> prompt, the message history — exactly as it was sent to the model. Requires
> Node 18+. Anthropic `/v1/messages` only."

Terminal summary format, verbatim:

> "```
> [agent-proxy] 69 tools · 154,946 tool bytes · 65,538 real input tokens
>   Workflow      21229 B  ~5307 tok
>   DesignSync     8978 B  ~2245 tok
>   Monitor        7767 B  ~1942 tok
>   …
> ```"

Log path, verbatim: `"Each request is written to `./logs/<timestamp>_anthropic.md`"`.

**Answering the developer's specific questions:**

| Question | Answer | Status |
|---|---|---|
| Actual name | `agent-proxy` | VERIFIED |
| Repo URL | the gist above (NOT a repo, NOT an npm package) | VERIFIED |
| What it captures | the **entire request body** as sent: every tool schema, the system prompt, the message history; plus byte and estimated-token size per tool | VERIFIED (README verbatim) |
| How it hooks in | **HTTP reverse proxy**, not SDK middleware and not OTel. Client is redirected with `ANTHROPIC_BASE_URL=http://localhost:8787` | VERIFIED |
| Scope | **Anthropic `/v1/messages` only** — it is not a general "any LLM provider" interceptor | VERIFIED |
| Dependencies | zero; Node 18+ | VERIFIED |
| Licence | **UNVERIFIED — no licence is stated.** The gist contains only `README.md` and `proxy.mjs`; no `LICENSE` file, and the README text contains no licence line. GitHub Gists carry no default licence. | UNVERIFIED |
| Latest version + date | **No version number exists** — it is a gist, not a released package. Last updated `2026-09-13T06:56:20Z`. | PARTIAL |

**Candidates checked and RULED OUT:**

- `evalite` — https://github.com/mattpocock/evalite. Its own README `[verbatim-bytes]` reads:
  `"Evalite: the TypeScript-native, local-first tool for testing LLM-powered apps."` The repo-list
  description reads `"Evaluate your LLM-powered apps with TypeScript"`, last updated `Apr 28, 2026`
  (https://github.com/mattpocock?tab=repositories) `[via WebFetch]`. It is an **evaluation
  framework**, not a request-payload interceptor. I did **not** verify whether evalite additionally
  records provider payloads in its traces — that is UNVERIFIED and out of scope for the description
  the developer gave.
- `ai-hero` / `ai-hero-cli` — course material and a CLI; nothing in the repo listing describes
  payload interception. `UNVERIFIED` as non-matches beyond their descriptions.
- Vercel AI SDK middleware/telemetry — **not investigated**; `agent-proxy` matched the description
  exactly so I stopped. UNVERIFIED as an alternative.

**Relevance to the Rust switch (informational).** `agent-proxy` proves the *observable* is the raw
HTTP request body at the provider boundary, and the *mechanism* is base-URL redirection. That is a
transport-layer observation, not an in-process one: it sees exactly what the wire carried, including
context the CLI itself does not report. A Rust equivalent that logs "what was loaded into an agent at
start" from *inside* the spawner is observing a different thing — the declaration — and the two can
disagree. That disagreement is the whole value of Pocock's tool.

---

## 2. Claude Code permissions — is deny-all-by-default with an explicit allow-list supported?

All quotes PRIMARY from Anthropic's own docs. Note the docs have **moved**:
`https://docs.claude.com/en/docs/claude-code/iam` now 301-redirects to `https://code.claude.com/docs/en/iam`,
which serves the Authentication page. The permissions content lives at
**https://code.claude.com/docs/en/permissions**. All `permissions` quotes below are
`[verbatim-bytes]` — read from a persisted full-page capture of that URL.

### (a) Documented permission modes

Verbatim from the mode table (https://code.claude.com/docs/en/permissions#permission-modes):

> | `default` | Prompts for permission on first use of each tool. Labeled Manual in the CLI, the VS Code and JetBrains extensions, and the desktop app, and Claude Code accepts `manual` as an alias. …
> | `acceptEdits` | Automatically accepts file edits and common filesystem commands such as `mkdir`, `touch`, `mv`, and `cp` for paths in the working directory or `additionalDirectories`
> | `plan` | Claude reads files and runs read-only shell commands to explore but doesn't edit your source files; …
> | `auto` | Auto-approves tool calls with background safety checks that verify actions align with your request
> | `dontAsk` | Auto-denies every call that would otherwise prompt; file reads in your working directories and other actions that need no approval still run, as do tools pre-approved via `/permissions` or `permissions.allow` rules. `AskUserQuestion`, MCP tools marked [`requiresUserInteraction`], and connector tools [your organization set to `ask`] in sessions where that setting reaches Claude Code are denied even if you've allowed them
> | `bypassPermissions` | Skips permission prompts, except for the [actions no mode auto-approves]

Six modes: `default` (alias `manual`), `acceptEdits`, `plan`, `auto`, `dontAsk`, `bypassPermissions`.

### (b) Can `settings.json` express "deny everything not explicitly allowed"?

**VERDICT: YES — via `permissions.defaultMode: "dontAsk"` plus a `permissions.allow` list. `deny` on
its own is a blocklist, and `allow` on its own is an auto-approve list, not an exclusive gate.**

Two documented facts establish this.

1. `allow` is an **auto-approval** list, not an availability gate. Verbatim
   (https://code.claude.com/docs/en/permissions#manage-permissions):

   > "* **Allow** rules let Claude Code use the specified tool without manual approval.
   > * **Ask** rules prompt for confirmation whenever Claude Code tries to use the specified tool.
   > * **Deny** rules prevent Claude Code from using the specified tool."

   So a tool in none of the three arrays is neither allowed nor denied — under `default` mode it
   **prompts**, per the mode table: `"Prompts for permission on first use of each tool."`

2. `dontAsk` converts that residual prompt into a denial. Verbatim, mode table:
   `"Auto-denies every call that would otherwise prompt"`. Combined with
   `"as do tools pre-approved via `/permissions` or `permissions.allow` rules"`, this is exactly
   deny-by-default-with-an-allow-list.

**Two documented carve-outs that make it not a perfect closure — quote them before relying on it:**

- Verbatim, mode table: actions `"that need no approval still run"` — specifically
  `"file reads in your working directories"` and, per the headless page,
  `"the [read-only command set]"`. So `dontAsk` is **not** "nothing runs without an allow rule";
  read-only work still runs.
- Verbatim (https://code.claude.com/docs/en/settings, line 717 of capture):
  > "`permissions.allow` rules, `permissions.additionalDirectories`, `extraKnownMarketplaces`, and
  > most [`env`] values apply only after each teammate [trusts the folder]. Until then they still see
  > prompts and don't get plugins from a marketplace the file declares. `deny` and `ask` rules apply
  > right away."

**A separate, stronger mechanism exists for tool AVAILABILITY** (CLI-only, not a settings key):
verbatim from https://code.claude.com/docs/en/cli-reference `[via WebFetch]`:

> "`--tools` | Restrict which tools are available to Claude in this session. Accepts a preset
> (`default`, `readonly`, `bash`, `edit`, `read`, `mcp`, `search`, `web`, or `all`) or
> space-separated [permission rule syntax] patterns. … Requires Claude Code v2.1.182 or later"

and, on `--allowedTools`: `"To restrict which tools are available, use `--tools` instead."`
**UNVERIFIED:** whether `--tools` has a `settings.json` equivalent. The settings-reference
permissions entries I retrieved list only `allow`, `ask`, `deny`, `defaultMode`,
`disableBypassPermissionsMode`, `disableAutoMode`, `additionalDirectories`.

### (c) Documented precedence between allow / ask / deny / defaultMode

Verbatim (https://code.claude.com/docs/en/permissions#manage-permissions):

> "Rules are evaluated in order: deny, then ask, then allow. The first match in that order determines
> the outcome, and rule specificity doesn't change the order."

> "A broad deny rule like `Bash(aws *)` blocks every matching call, including calls that also match a
> narrower allow rule like `Bash(aws s3 ls)`. An allow rule can't carve an exception out of a deny
> rule. The same precedence applies between ask and allow: a matching ask rule prompts even when a
> more specific allow rule also matches the same call."

Rules vs. mode: the mode is the **fallback for unmatched calls**, not a peer of the rules. Verbatim
from the headless page `[via WebFetch]`:
`"Permission rules, [PermissionRequest hooks], and the permission mode you set still decide every call
first; Claude Code denies only the requests that nothing else resolves."`

Settings-file precedence, verbatim (https://code.claude.com/docs/en/permissions#settings-precedence):

> "Permission rules follow the same [settings precedence] as all other Claude Code settings, with
> managed settings highest: no other level, including command line arguments, can override a managed
> permission rule."

> "If a tool is denied at any level, no other level can allow it. For example, a managed settings deny
> can't be overridden by `--allowedTools`, and `--disallowedTools` can add restrictions beyond what
> managed settings define."

Settings-file order, verbatim from the precedence diagram on
https://code.claude.com/docs/en/settings `[verbatim-bytes from persisted capture]`, highest first:
`Managed settings` (`managed-settings.json, MDM, or the claude.ai console`) → `Command line`
(`claude --settings`) → `Project local` (`.claude/settings.local.json`) → `Shared project`
(`.claude/settings.json`) → `User` (`~/.claude/settings.json`).

Hook interaction, verbatim (permissions page):
> "Hook decisions don't bypass permission rules. Claude Code evaluates deny and ask rules regardless
> of what a PreToolUse hook returns: a matching deny rule blocks the call, and a matching ask rule
> still prompts even when the hook returned `"allow"` or `"ask"`."

Also verbatim, and directly relevant to any Rust-side audit:
> "Permission rules are enforced by Claude Code, not by the model. Instructions in your prompt or
> `CLAUDE.md` shape what Claude tries to do, but they don't change what Claude Code allows."

### (d) Is `--allowedTools` / `permissions.allow` an exclusive allow-list under `claude -p`? What happens to a tool in NEITHER list?

**VERDICT: NO, not by itself.** `--allowedTools` is an auto-approve list. Verbatim, cli-reference
`[via WebFetch]`: `"--allowedTools, --allowed-tools | Tools that execute without prompting for
permission. … To restrict which tools are available, use --tools instead."`

Starting mode under `-p`, verbatim, cli-reference `[via WebFetch]`:
> "Without this flag or `--dangerously-skip-permissions`, a new session starts in the permission mode
> described in [which permission mode a session starts in]. For `-p`, that's `default` when nothing is
> configured"

and headless page `[via WebFetch]`:
> "For `-p`, the [built-in starting permission mode] is Manual on every plan, so pass the permission
> mode you want"

**What happens to a tool in neither list under `-p`:** it would prompt, and in a `-p` run with no
permission host there is nobody to answer, so it is **denied**. Verbatim, headless page
`[via WebFetch]`:
> "With the flag, your run doesn't consult the host or wait on it. Anything that would prompt is
> denied unless a `PermissionRequest` hook allows it, Claude is told that nobody can approve the
> request and not to retry it, and the run continues. **In a `-p` run with no host, these requests are
> denied either way**, and the flag also tells Claude not to retry them."

The documented way to make that explicit rather than incidental, verbatim, headless page:
> "* **`dontAsk`**: Claude Code denies every call that would otherwise prompt, which is useful for
> locked-down CI runs. Actions that need no approval in Manual mode still run, such as file reads in
> your working directories and the [read-only command set], and so do actions your `--allowedTools`
> entries or `permissions.allow` rules cover."

Denials are observable in the stream, verbatim, headless page:
> "With `--output-format stream-json`, denials appear as `permission_denied` system messages, and the
> final result message lists them in `permission_denials`."

`--permission-prompts none` requires v2.1.259+: `"Earlier versions reject it with an unknown-option
error."`

### (e) `disableBypassPermissionsMode` / managed-settings enforcement of allow-list-only

Verbatim (permissions page):
> "To prevent `bypassPermissions` or `auto` mode from being used, set
> `permissions.disableBypassPermissionsMode` or `permissions.disableAutoMode` to `"disable"` in any
> [settings file]. These are most useful in [managed settings] where they can't be overridden."

> "`disableBypassPermissionsMode` is typically placed in managed settings to enforce organizational
> policy, but it works from any scope. A user can set it in their own settings to lock themselves out
> of bypass mode."

Settings-reference entry, verbatim `[via WebFetch]`:
> "`permissions.disableBypassPermissionsMode` — Prevent anyone from entering [bypassPermissions mode]
> … Scope: Any file"

Managed settings, verbatim (permissions page):
> "For organizations that need centralized control, administrators deploy managed settings that user
> and project settings can't override, apart from a few [security-sensitive keys]."

**A constraint that matters for where you put `defaultMode`.** Verbatim
(https://code.claude.com/docs/en/settings, line 699 of capture) `[verbatim-bytes]`:
> "**The file can't set that value.** [`permissions.defaultMode`] values `auto` and
> `bypassPermissions` don't take effect from project or local settings; set them in user or managed
> settings instead, or pass `--permission-mode` for one session. Before v2.1.257, `bypassPermissions`
> took effect from any file."

**UNVERIFIED:** that sentence names only `auto` and `bypassPermissions`. Whether `dontAsk` therefore
takes effect from project/local settings is an **inference I did not find stated**, and I am not
asserting it. If the plan is to ship `dontAsk` in a checked-in `.claude/settings.json`, that needs an
executed test, not this document.

**UNVERIFIED:** there is no documented single key meaning "allow-list only". The closest documented
composition is `defaultMode: "dontAsk"` + `permissions.allow`, optionally narrowed further by
`--tools`, with `disableBypassPermissionsMode` + `disableAutoMode` in managed settings so nobody can
step out of it.

**Relevance to the Rust switch (informational).** What is *observable* here for a start-of-agent
key/value dump: the effective permission mode, the resolved `allow`/`ask`/`deny` arrays and the file
each rule came from (`/permissions` shows this: `"The dialog lists all permission rules and the
`settings.json` file each rule comes from"`), the `--tools` restriction, and at runtime the
`system/init` event's `tools`, `mcp_servers`, `plugins`, `plugin_errors`, `mcp_server_errors` fields
under `--output-format stream-json`. Verbatim, headless page: `"The `system/init` event reports
session metadata including the model, tools, MCP servers, and loaded plugins."` That is the
documented in-band equivalent of the thing Pocock's proxy observes out-of-band — and the two differ,
which is why observing only one is a weaker claim than observing both.

---

## 3. Does OpenAI OAuth still work from Claude Code?

**VERDICT: The premise does not hold — Claude Code documents no OpenAI/ChatGPT model provider at all,
so there is nothing for OpenAI OAuth to authenticate *to* inside Claude Code. OAuth to ChatGPT works
in the `codex` CLI, through codex's own `codex login` and `~/.codex/auth.json`, entirely independent
of Claude Code.**

### Claude Code side (PRIMARY)

Documented model providers, from
https://code.claude.com/docs/en/third-party-integrations `[via WebFetch]` — the comparison table's
columns are exactly:

> "Claude for Teams/Enterprise | Anthropic Console | Amazon Bedrock | Claude Platform on AWS | Google
> Cloud's Agent Platform, formerly Vertex AI | Microsoft Foundry"

and the setup list:

> "* [Claude for Teams or Enterprise] * [Anthropic Console] * [Claude apps gateway], a self-hosted
> gateway that adds IdP sign-in in front of Amazon Bedrock, Claude Platform on AWS, Google Cloud's
> Agent Platform, Microsoft Foundry, or the Anthropic API * [Amazon Bedrock] * [Claude Platform on
> AWS] * [Google Cloud's Agent Platform] * [Microsoft Foundry]"

Supported credential types, verbatim from https://code.claude.com/docs/en/authentication
(the page `.../claude-code/iam` now redirects to) `[via WebFetch]`:

> "**Supported authentication types**: claude.ai credentials, Claude API credentials, Microsoft
> Foundry Auth, Bedrock Auth, Vertex Auth, Anthropic profile and [Workload Identity Federation]
> credentials, and [Claude apps gateway] session tokens."

**OpenAI appears nowhere in either list.** This is a negative claim and I state its basis precisely:
it rests on two enumerations the vendor presents as complete, not on an exhaustive search of every
Claude Code doc page. Treat it as strong but not absolute.

### Codex side (PRIMARY)

From OpenAI's own auth doc, https://learn.chatgpt.com/docs/auth (also served at
`https://learn.chatgpt.com/docs/auth.md`; `https://developers.openai.com/codex/...` 308-redirects to
`learn.chatgpt.com`) `[via WebFetch]`:

> "When you sign in with ChatGPT from the ChatGPT desktop app, Codex CLI, or IDE extension, the
> sign-in flow opens a browser window."

> "Run `codex login`, then complete the browser flow."

> "Codex caches login details locally in a plaintext file at `~/.codex/auth.json` or in your
> OS-specific credential store."

> "For sign in with ChatGPT sessions, Codex refreshes tokens automatically during use before they
> expire."

Headless / non-browser routes, verbatim:
> "In the interactive login UI, select Sign in with Device Code. Run `codex login --device-auth`."

API-key route, verbatim:
> "Pipe the key to `codex login` through stdin: `printenv OPENAI_API_KEY | codex login --with-api-key`"

### Any documented 2026 change to OAuth support?

From https://learn.chatgpt.com/docs/changelog `[via WebFetch]`, the only auth-adjacent 2026 entries
retrieved:

> "**September 9, 2026 — Codex CLI 0.154.0:** MCP connections coordinate OAuth token refreshes and
> surface login challenges when refresh fails [#42413, #42552]"

> "**September 9, 2026 — Codex CLI 0.154.0:** Startup avoids running workspace-controlled helpers
> before trust is established [#42324]"

> "**September 3, 2026 — Codex CLI 0.153.0:** Remembered MCP tool approvals are scoped to the selected
> app account [#42133]"

Both OAuth entries concern **MCP server** OAuth, not the `codex login` account flow. **No 2026 entry
retrieved removes, deprecates or restricts ChatGPT OAuth sign-in for `codex`.** UNVERIFIED as an
exhaustive statement — I read the changelog through a summarising fetch, not byte by byte.

### Plain answer to the developer's phrasing

**"Only via codex's own auth.json, not natively in Claude Code" — yes, that is correct as documented
today (2026-09-15).** `codex` invoked as a subprocess from Claude Code is just Claude Code running a
shell command; it reads `~/.codex/auth.json` exactly as it would from any other parent process.
**UNVERIFIED:** no Anthropic or OpenAI doc I retrieved says anything at all about invoking `codex`
from inside Claude Code, in either direction. That combination is undocumented, not blessed.

**Relevance to this repo (informational only, not a recommendation):** HYLLA §5 already routes Sol
through `codex exec` authenticating from `~/.codex/auth.json`, which is consistent with the documented
model above.

---

## SELF-AUDIT

Every claim above against the tool call that backs it. Any row without a backing call would be
deleted or relabelled; none were.

| # | Claim | Backing tool call | Source class | Verdict |
|---|---|---|---|---|
| 1.1 | Tool is named `agent-proxy` and is a gist by mattpocock | `curl` raw `README.md`; `WebFetch` gists API | PRIMARY | VERIFIED |
| 1.2 | Gist created 2026-07-07T11:51:08Z, updated 2026-09-13T06:56:20Z; 2 files, sizes | `WebFetch` api.github.com/gists/5b3d… | PRIMARY | VERIFIED (via WebFetch rendering) |
| 1.3 | Captures entire request: tool schemas, system prompt, message history | `curl` raw README, verbatim bytes | PRIMARY | VERIFIED |
| 1.4 | Hooks in via `ANTHROPIC_BASE_URL` reverse proxy on :8787 | `curl` raw README, verbatim bytes | PRIMARY | VERIFIED |
| 1.5 | Anthropic `/v1/messages` only; Node 18+; zero deps | `curl` raw README, verbatim bytes | PRIMARY | VERIFIED |
| 1.6 | No licence stated | `curl` raw README (no licence text); gists API file list shows only README.md + proxy.mjs | PRIMARY | UNVERIFIED (absence, reported as such) |
| 1.7 | No version number; it is a gist not a package | same as 1.2 | PRIMARY | PARTIAL |
| 1.8 | evalite is an eval framework, README text | `curl` raw evalite readme.md | PRIMARY | VERIFIED |
| 1.9 | evalite repo last updated Apr 28 2026 | `WebFetch` github.com/mattpocock?tab=repositories | PRIMARY | VERIFIED |
| 1.10 | Vercel AI SDK middleware not investigated | — (no call) | — | **UNVERIFIED, stated as such** |
| 2.1 | Six permission modes and their definitions | `Read` of persisted capture of code.claude.com/docs/en/permissions, lines 78-85 | PRIMARY | VERIFIED |
| 2.2 | allow/ask/deny semantics | same capture, lines 56-58 | PRIMARY | VERIFIED |
| 2.3 | "deny, then ask, then allow", first match wins | same capture, line 60 | PRIMARY | VERIFIED |
| 2.4 | allow cannot carve an exception out of deny | same capture, line 62 | PRIMARY | VERIFIED |
| 2.5 | bare-name deny removes tool from context | same capture, line 64 | PRIMARY | VERIFIED |
| 2.6 | `dontAsk` auto-denies what would prompt | same capture, line 84 | PRIMARY | VERIFIED |
| 2.7 | disableBypassPermissionsMode / disableAutoMode set to "disable", any settings file | same capture, lines 91, 632 | PRIMARY | VERIFIED |
| 2.8 | Managed settings highest; deny at any level wins | same capture, lines 636, 638 | PRIMARY | VERIFIED |
| 2.9 | Hooks do not bypass deny/ask | same capture, line 536 | PRIMARY | VERIFIED |
| 2.10 | Rules enforced by Claude Code, not the model | same capture, line 69 | PRIMARY | VERIFIED |
| 2.11 | allow rules wait for folder trust; deny/ask apply immediately | `rg` over persisted capture of code.claude.com/docs/en/settings, line 717 | PRIMARY | VERIFIED |
| 2.12 | `auto`/`bypassPermissions` defaultMode ineffective from project/local | same settings capture, line 699 | PRIMARY | VERIFIED |
| 2.13 | Whether `dontAsk` works from project/local settings | — (not stated in any retrieved doc) | — | **UNVERIFIED, flagged** |
| 2.14 | Settings precedence ladder (managed→CLI→local→project→user) | `WebFetch` code.claude.com/docs/en/settings, precedence diagram | PRIMARY | VERIFIED |
| 2.15 | `--allowedTools` = auto-approve, not availability; `--tools` restricts availability | `WebFetch` code.claude.com/docs/en/cli-reference (two calls) | PRIMARY | VERIFIED |
| 2.16 | `-p` starts in `default`/Manual | `WebFetch` cli-reference + headless | PRIMARY | VERIFIED |
| 2.17 | Under `-p` with no host, prompting requests are denied either way | `WebFetch` code.claude.com/docs/en/headless | PRIMARY | VERIFIED |
| 2.18 | `permission_denied` / `permission_denials` in stream-json | `WebFetch` headless | PRIMARY | VERIFIED |
| 2.19 | `--permission-prompts` requires v2.1.259+ | `WebFetch` headless | PRIMARY | VERIFIED |
| 2.20 | `system/init` reports model, tools, MCP servers, plugins | `WebFetch` headless | PRIMARY | VERIFIED |
| 2.21 | settings-reference permissions key list | `WebFetch` code.claude.com/docs/en/settings-reference | PRIMARY | VERIFIED |
| 2.22 | No `--tools` equivalent settings key | derived from 2.21's enumeration only | PRIMARY | **UNVERIFIED (absence), flagged** |
| 2.23 | `docs.claude.com/.../iam` 301s to `code.claude.com/docs/en/iam` | `WebFetch` returned the redirect | PRIMARY | VERIFIED |
| 3.1 | Claude Code provider list contains no OpenAI | `WebFetch` code.claude.com/docs/en/third-party-integrations | PRIMARY | VERIFIED (enumeration-based) |
| 3.2 | Supported authentication types list | `WebFetch` code.claude.com/docs/en/authentication | PRIMARY | VERIFIED |
| 3.3 | `codex login` opens browser ChatGPT OAuth | `WebFetch` learn.chatgpt.com/docs/auth.md | PRIMARY | VERIFIED |
| 3.4 | `~/.codex/auth.json` plaintext cache; auto token refresh | same | PRIMARY | VERIFIED |
| 3.5 | `codex login --device-auth`, `--with-api-key` | same | PRIMARY | VERIFIED |
| 3.6 | developers.openai.com 308s to learn.chatgpt.com | `WebFetch` returned two such redirects | PRIMARY | VERIFIED |
| 3.7 | 2026 changelog OAuth entries are MCP-scoped, none remove ChatGPT OAuth | `WebFetch` learn.chatgpt.com/docs/changelog | PRIMARY | PARTIAL — not an exhaustive read |
| 3.8 | Invoking codex from Claude Code is undocumented by both vendors | — (absence across 3.1-3.7 retrievals) | — | **UNVERIFIED (absence), flagged** |

**No listening socket was bound. No file was created other than this one. No repo file was edited.**

**Shell-I/O directive:** I did **not** receive the auto-mode shell-reads/heredoc-writes
system-reminder in this session. Per HYLLA §11 a silent recipient is not evidence of absence; I am
reporting the non-receipt as required. Two `curl` calls were used to obtain **remote** bytes
verbatim, which is running a network client, not using the shell as a local file interface.
