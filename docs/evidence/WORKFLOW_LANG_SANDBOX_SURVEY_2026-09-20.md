# Workflow engine — SURVEY 3: language options + sandbox boundary, no-compile-trash first-class

Read-only survey. **No design proposed, no language picked.** Options + trade-offs only.
Every repo claim re-derived against the tree at this session's HEAD (`38317a27`). Every external
claim carries a URL. `UNKNOWN` = not verified, not guessed.

METHOD NOTE (disclosure): searches ran `rtk proxy rg`. Two file-range reads used a
`python3 -B` heredoc rather than `Read` — a §12 deviation, disclosed rather than hidden; no file
was written by it.

---

## 0. GROUND TRUTH — what Hylla already has

**Embedded runtime = rquickjs, pinned `0.12.1`** (`Cargo.toml:88`), vendoring quickjs-ng 0.15.1
(`crates/hylla-workflow/src/hooks.rs:105-107`).

Capability model, from `hooks.rs:19-27`: hooks see **ONLY** the injected `hylla` ops table —
`hylla.input`, `hylla.log`. quickjs-ng's `std`/`os` modules are **never registered**, so
`require`/`fetch`/`process` are `undefined`. Fresh runtime + context per `invoke` (no cross-hook
state). Every wallclock/entropy source neutralized: `Date.now`, `new Date()`, `Date()` string-form,
`performance.now`, `Math.random` — so replay is byte-identical.

Four guardrails, all installed by the sole constructor (`hooks.rs:6-17`, `configured_runtime`):
host-boundary `CapAllocator` heap cap · `set_max_stack_size` · `set_interrupt_handler` (dual: op-tick
budget + wall-clock deadline) · `set_gc_threshold`. Defaults `hooks.rs:124-133`: 8 MiB heap, 256 KiB
stack, 5_000_000 ops, 1 MiB GC threshold, 1000 ms deadline.

**Required host-crash refusal (the band you asked about):** quickjs-ng 0.15.1 GC-during-OOM null
deref SIGSEGVs the host when a genuine OOM lands in the inclusive cap band
**`1_970_000..=2_040_000`** — `hooks.rs:631` / `hooks.rs:637`. The constructor rejects that band
before allocation (`HookError::UnsafeMemoryLimit`). Separate hard floor 128 KiB (`hooks.rs:625`) —
below it quickjs starves mid-bootstrap and crashes the host. Removal only after an audited upstream
fix (SPEC.md:725-726, INV-210).

**Measured engine limitation, load-bearing for your "fail loudly BEFORE the run":**
`validate()` (`crates/hylla-workflow/src/validate.rs:142`) emits 17 typed codes
(`validate.rs:26-100`): ids, duplicate ids, unresolved edge endpoints, cycles, selector resolution
and selector ORDERING, loop `max_iterations`, nesting depth, conditional arms/default-arm rule,
blank prompt keys, and six gate codes. **NOT ONE of them parses, compiles, or type-checks the
inline hook JS.** Hook source is first evaluated lazily inside the run at
`crates/hylla-workflow/src/engine.rs:1450` (`rt.invoke(HookKind::Predicate, expr, input)`), on a
`spawn_blocking` thread with a FRESH `HookRuntime` per evaluation (`engine.rs:1503`). So today a
syntactically broken predicate is discovered **mid-chain**, exactly the failure shape you named.

**Composition already exists, by reference, with parameters.** `CompositeDef`
(`crates/hylla-workflow/src/def.rs:405`), `COMPOSITE_KIND = "composite"` (`def.rs:393`),
`resolve()` lowers every `{"kind":"composite",…}` node into the five primitives
(`def.rs:534-551`). A reference becomes a `Node::Parallel` scope wrapping the composite's body, so
lowering imposes no order the composite did not declare. Substitution is **single-pass** — a
composite body is a typed `Graph` and cannot itself contain a composite reference, so there is no
expansion depth to bound (`def.rs:537-541`).
**But the two shipped composites are `include_str!`-compiled** (`def.rs:478-480`:
`definitions/composites/judge.json`, `fusion.json`) — i.e. they are not downloadable, user-editable
assets. That is the still-open DL-196/DL-197 defect, recorded verbatim at
`docs/MVP_DECISIONS_LOG.md:4922-4928`.

**Denylist/allowlist, the repo's own ruling — read this before treating "never a denylist" as
policy.** DL-197 (`docs/MVP_DECISIONS_LOG.md:4892`) is a DEV ruling that HYLLA.md §1's "never a
denylist" **is wrong**, because lagom is two jobs: a denylist is CORRECT for CONTEXT MINIMALITY
(keeping `workflow`/`Bash`/`Read` out of an agent's advertised set keeps them out of its context
window), and a denylist is NOT the AUTHORITY boundary (measured bypass stands, not repealed). The
entry explicitly flags as UNDECIDED whether the AUTHORITY half should also be allowlist-shaped
(`MVP_DECISIONS_LOG.md:4918-4920`). Your survey instruction says allowlist; this ruling is the
thing it collides with, and it is your own. Reported, not resolved.

---

## 1. THE ENGINE YOU NAMED — Claude Code's dynamic workflow engine, first-party facts

Source: the first-party `workflow-authoring` skill loaded in this session (bundled in the binary;
no on-disk copy found under `~/.claude`, `/Applications`, or the node module roots).

- **Scripts are plain JavaScript, NOT TypeScript.** Verbatim: *"Scripts are plain JavaScript, NOT
  TypeScript — type annotations (`: string[]`), interfaces, and generics fail to parse."*
  **The engine you want to be like is UNTYPED.** Worth stating plainly before the type-safety
  question is settled.
- **Fail-before-run is a PARSE-and-literal check, not a type check.** `export const meta = {...}`
  must be a **pure literal** — no variables, calls, spreads, or template interpolation. Schemas are
  validated structurally (`{type:'object', properties:{...}}`, `required ⊆ properties`); an
  unsatisfiable schema *"throws at `agent()`"* — i.e. at the call, not before the run.
- **Sandbox = capability injection, same shape as hooks.rs.** *"No filesystem or Node.js API
  access."* `Date.now()`/`Math.random()`/argless `new Date()` **throw** — identical determinism
  trick to `hooks.rs:22-27`, and for the identical reason: resume.
- **Determinism buys resume.** `{scriptPath, resumeFromRunId}` — *"the longest unchanged prefix of
  `agent()` calls returns cached results instantly; the first edited/new call and everything after
  it runs live."*
- **No silent caps.** Concurrency `min(16, cpus-2)`; lifetime cap 1000 agents; a single
  `parallel()`/`pipeline()` accepts at most 4096 items and *"passing more is an explicit error, not
  a silent truncation."*
- **Saveable vs one-off is already the model.** Inline `script` = one-off (auto-persisted to a
  session file); `workflow(name)` resolves a saved workflow from a registry; `workflow({scriptPath})`
  runs a file. **Nesting is one level only** — `workflow()` inside a child throws. That is the same
  no-unbounded-expansion choice Hylla made at `def.rs:539-541`.
- **Auto-fire non-agent steps:** the script body is ordinary JS between `agent()` calls, so
  non-agent work is plain code run by the engine. There is no declared shell-command step primitive
  in that API surface.

---

## 2. EMBEDDED SCRIPTING RUNTIMES USABLE FROM RUST

| Runtime | Typing | Pre-run check | Disk artefacts | Sandbox mechanism |
|---|---|---|---|---|
| **rquickjs / quickjs-ng** (shipped) | dynamic JS | parse only (compile at eval) | **none** — runtime built + dropped inside `invoke`, no bytecode cache (`hooks.rs:92-94`) | injected-globals only; 4 guardrails; crash band refused |
| **Rhai** | dynamic | AST compiled ahead (`Engine::compile`) | none | engine-declared API only; `max_operations`, `max_string_size`, `max_array_size`, `max_map_size`; progress callback can terminate; "Don't Panic" guarantee — [rhai.rs](https://rhai.rs/), [github](https://github.com/rhaiscript/rhai) |
| **Starlark (starlark-rust, Meta/Buck)** | dynamic, Python subset | parse + static resolve | none | **deterministic and hermetic by default: "Execution cannot access the file system, network, system clock. It is safe to execute untrusted code."** — [starlark-rust](https://github.com/facebook/starlark-rust), [starlark-lang.org](https://starlark-lang.org/) |
| **Gluon** | **static, type-inferred** | full type-check before run | none | embeddable; sandbox properties UNKNOWN (not verified); maintenance status UNKNOWN — [gluon-lang/gluon](https://github.com/gluon-lang/gluon) |
| **Rune** | dynamic (duck-typed) | compiles to Runestick VM | none | *"a number of program correctness features you get through static typing will be sorely lacking"* — [rune-rs book](https://rune-rs.github.io/book/introduction.html) |
| **Koto** | dynamic + optional **runtime** type hints | none for types (checked at assignment) | none | [koto.dev](https://koto.dev/docs/next/language/) |
| **Steel** | **CONFLICTING — UNKNOWN** | — | — | The repo README calls it *"An embeddable and extensible scheme dialect built in Rust"* with no typing claim ([github](https://github.com/mattwparas/steel)); a secondary source expands the name as "Statically-Typed Embedded Expression Language". **Do not rely on the static-typing claim without reading the crate.** |
| **CEL (Common Expression Language)** | gradual typing | **yes — checked, non-Turing-complete** | none | *"non-Turing complete… doesn't allow unbounded loops… mathematically guaranteed to terminate in a predictable amount of time"*, and *"orders of magnitude faster than equivalently sandboxed JavaScript"* — [cel.dev](https://cel.dev/), [cel-spec](https://github.com/cel-expr/cel-spec). Rust impl (`cel-rust`) state UNKNOWN. |

Two things every row above shares and that matters for your hard constraint: **an embedded
interpreter writes nothing to disk.** Compilation is in-memory and dies with the process. The
no-compile-trash constraint is satisfied *for free* by this whole family, and is only in tension
with the AOT/WASM family in §3.

---

## 3. TYPED OPTIONS THAT LEAVE NO BUILD ARTEFACTS

### 3a. Typed DSL checked ahead of the run, no compilation at all
Shape: your own grammar, parsed and type-checked into a Rust AST, interpreted.
- Fail-before-run: **yes, total** — the check IS the parse.
- Artefacts: **none.**
- Sandbox: by construction — the DSL has only the operations you gave it; there is nothing to
  remove because nothing ambient was ever there.
- Cost: you own a language. Prior art says the ones that survive are deliberately small
  (Starlark = Python subset with I/O removed; CEL = expressions with no unbounded loops).
- UNKNOWN: whether a DSL big enough for your "auto-fire a shell step" use stays small.

### 3b. WASM components — typed interfaces, sandboxed by construction, composable
- **Typing/composition is real and is the strongest in the survey.** A WIT `world` is a set of
  directional interfaces; *"Connecting up some or all of a component's imports to other components'
  matching exports is called composition"*
  ([component-model book](https://component-model.bytecodealliance.org/design/worlds.html),
  [composing](https://component-model.bytecodealliance.org/composing-and-distributing/composing.html)).
  `wac` is *"a declarative superset of wit for describing how components are composed together"*
  ([wac](https://github.com/salmans/wac)); `wac targets` checks a component against a world.
- **Sandbox is capability-based with no ambient authority.** WASI: a module *"can only perform
  operations that the host explicitly grants"*; filesystem access comes only from **preopened
  directories** handed in at startup ([wasi.dev/security](https://wasi.dev/security),
  [wasmtime WASI tutorial](https://github.com/bytecodealliance/wasmtime/blob/main/docs/WASI-tutorial.md)).
  Extism adds host-controlled HTTP, runtime limiters and timers on top
  ([extism.org](https://extism.org/)). Fuel metering bounds CPU.
- **WHERE THE ARTEFACTS LIVE — this is the honest answer to your hard constraint, and it is
  the worst in the survey:**
  1. **The component binary itself.** For a JS/TS component the engine ships INSIDE it:
     ComponentizeJS embeds StarlingMonkey (SpiderMonkey compiled to Wasm), pre-initialized with
     Wizer; **reported total embedding size ≈ 8 MB**
     ([ComponentizeJS](https://github.com/bytecodealliance/ComponentizeJS)). A Rust-authored
     component is far smaller, but a JS-authored one costs ~8 MB **per module** unless the engine
     is shared.
  2. **A compilation cache that GROWS.** Wasmtime's cache is opt-in
     (`Config::cache`, [docs](https://docs.wasmtime.dev/api/wasmtime/struct.Config.html)) and its
     defaults are: directory = the `directories` crate's `cache_dir` (exact macOS path
     **UNVERIFIED**), **`cleanup-interval = "1h"`, `files-total-size-soft-limit = "512Mi"`,
     `optimizing-compression-task-timeout = "30m"`, `worker-event-queue-size = "16"`**
     ([cli-cache](https://docs.wasmtime.dev/cli-cache.html)). So it is bounded and self-cleaning —
     **but the soft limit is 512 MiB by default, and it is a soft limit.**
  3. **Optional AOT artefacts.** `Component::serialize`/`deserialize` let you precompile and store
     `.cwasm` yourself — that is disk you chose to spend, not disk that accumulates behind you.
  - For contrast on how bad a module cache can get: Dagger's engine GC *"attempts to keep the
    long-term cache storage under 75% of the total disk"*
    ([Dagger cache](https://docs.dagger.io/configuration/cache/)). That is the failure mode you
    described living through.
- Fail-before-run: **yes** — `wac targets` / world conformance is checkable ahead of execution.

### 3c. TypeScript type-checked ahead of time, executed as JavaScript
- **This is now a first-class, artefact-free path, because Node erases types instead of compiling
  them.** *"In strip mode Node.js replaces every type annotation with whitespace instead of
  compiling the file, so line and column numbers in stack traces match the source exactly, with no
  source maps."* Default-on for `.ts` from Node 23.6 / 22.18 LTS
  ([Node docs](https://nodejs.org/api/typescript.html)).
- **CRITICAL CAVEAT:** *"Node.js never type-checks and never reads tsconfig.json."* Stripping is
  NOT checking. Type safety requires a separate checker pass.
- **The checker pass can be artefact-free too:** `tsc --noEmit` writes no `.js`. `.tsbuildinfo` is
  written only under `incremental`/`-b`
  ([tsconfig incremental](https://www.typescriptlang.org/tsconfig/incremental.html)). The Go-native
  checker `tsgo` (`@typescript/native-preview`) is the fast form; reported cold 6.7s → 2.1s on a
  real monorepo ([PkgPulse](https://www.pkgpulse.com/guides/tsgo-vs-tsc-typescript-7-go-compiler-2026)).
  TypeScript 7 stable target reported as late June/early July 2026 — **treat as UNVERIFIED**.
- **Sandbox: this is the weak leg.** Node has no capability sandbox of the kind WASI or quickjs
  gives; Deno does, and it is path-scoped: *"An allow-read or deny-read permission can be scoped to
  a specific path (and if the path is a directory, any sub paths)"*, and Deno *"is sandboxed by
  default: code cannot touch the file system, network, environment, or run subprocesses unless you
  allow it"* ([Deno permissions](https://docs.deno.com/runtime/reference/permissions/)).
  Choosing this path means choosing a JS host, and the host choice IS the sandbox choice.
- Second caveat: type stripping handles **erasable syntax only** — `enum`, runtime `namespace`, and
  constructor parameter properties need `--experimental-transform-types`.

### 3d. Schema-checked declarative format with expressions, no general-purpose language
- **CUE:** *"types are values and values are types"*; validation-first;
  *"CUE unifies types and values in a single lattice where unification is commutative, associative,
  and idempotent"* ([cuelang](https://cuelang.org/docs/concept/configuration-use-case/),
  [comparison discussion](https://github.com/cuelang/cue/discussions/669)). Composition is the
  lattice, which is why it is the one people reach for when merging config fragments.
- **Neighbours:** Jsonnet *"is similar, but lacks the ability to express types"*; Dhall is typed and
  not Turing-complete but *"lacks the detailed typing of CUE"*; Nickel, KCL and Pkl are
  gradually/dynamically typed with first-class data validation
  ([KCL landscape](https://www.kcl-lang.io/blog/2022-declarative-config-overview),
  [pkl discussion](https://github.com/apple/pkl/discussions/7)).
- Expressions inside a declarative format = CEL's exact niche (§2), and its termination guarantee
  is the reason Kubernetes-adjacent systems put it there.
- Fail-before-run: **total.** Artefacts: **none.** Sandbox: **nothing to sandbox** — no I/O exists
  in the language; every effect is a host-implemented step.
- Note for your own history: `docs/evidence/WORKFLOW_ENGINE_RESEARCH_2026-09-08.md` §2-§3 already
  surveyed serde formats for hand-authoring and JSON-Schema authoring ergonomics. Not repeated here.

---

## 4. THE SANDBOX BOUNDARY — what each level GENUINELY enforces

Ordered weakest to strongest. The distinction you asked to be named explicitly is at the top.

**REFUSING A CALL vs REMOVING A CAPABILITY — the difference, stated.**
*Refusing by name* = the capability still exists in the process; a gate compares a string against a
list and says no. It fails against any spelling the list did not anticipate, and it buys nothing for
context size because the tool is still advertised. Your own tree has this measured twice: DL-197
(`MVP_DECISIONS_LOG.md:4913-4917`) keeps the measured-bypass finding standing, and
`HYLLA.md` §6 records that `subagent_gate.py` and `commit_fmt_guard.py` *"both read a command
string, so a shell alias, a function wrapping git, or a glued metacharacter … is invisible to
them."*
*Removing the capability* = the operation is not reachable from inside. quickjs with `std`/`os`
never registered has no `require` to call (`hooks.rs:20-21`); a WASI component with no preopen has
no descriptor to open a file with. **There is no spelling that reaches an absent function.**

| Level | What it genuinely enforces | What it only looks like |
|---|---|---|
| **1. Name allowlist of commands/tools** | context minimality (an unadvertised tool costs no tokens) — DL-197's first half | NOT an authority boundary: string matching, alias/metachar bypasses measured in this repo |
| **2. Injected-ops interpreter** (quickjs today, Starlark, CEL, Rhai) | absolute for *ambient* I/O — the function does not exist. Plus quantitative caps: memory, stack, ops, deadline (`hooks.rs:6-17`) | does not confine anything the host op itself does. If you inject `run_command`, the sandbox ends there |
| **3. Capability handles** (WASI preopens, Extism host functions) | path-scoped authority: the module holds a descriptor for exactly the directory you handed it, and cannot name another ([wasi.dev/security](https://wasi.dev/security)) | requires the whole step to be compiled to Wasm; a native subprocess escapes it entirely |
| **4. OS-level per-process sandbox** (macOS Seatbelt, Linux Landlock/bubblewrap + seccomp) | kernel-enforced fs/network confinement **inherited by child processes** — the only level that survives spawning `rm -rf` | platform-specific, deprecated-but-used, and has documented holes (below) |

**Level 4, concretely, from the closest prior art you already run.** Claude Code's sandboxed Bash
tool ([sandboxing docs](https://code.claude.com/docs/en/sandboxing)): *"you define which files and
network domains commands can touch, and the operating system enforces that boundary for every Bash,
PowerShell, or Monitor command and its child processes."* macOS = Seatbelt; Linux/WSL2 = bubblewrap
+ socat, with an **optional** seccomp filter for Unix-domain-socket blocking. Rule algebra is
allow/deny with **narrower-wins**: `"denyRead": ["~/"]` + `"allowRead": ["~/projects"]` opens only
that subtree; `"allowRead": ["~/"]` + `"denyRead": ["~/.env"]` keeps the secret blocked, *"so a
broad allow can't silently re-expose a secret"*. Writable by default = cwd + session temp dir +
`--add-dir` directories; widen with `sandbox.filesystem.allowWrite`.

**And the escape hatch is the exact mechanism you described wanting.** `dangerouslyDisableSandbox`:
*"Claude analyzes the violation and may retry the command with the `dangerouslyDisableSandbox`
parameter"*, going through the normal permission flow; `"allowUnsandboxedCommands": false` makes the
engine **ignore the parameter entirely**. There is also `excludedCommands` for tools that must run
outside. So: default-deny, declared widening, a named dangerous override, and an administrator lock
that removes the override. That is a shipped instance of your shape — reported, not endorsed.

**Level-4 honesty, same source:** `sandbox-exec` is deprecated by Apple but still used, including by
Claude Code's sandbox-runtime. Known holes in the shipped implementation: Go-based CLIs (`gh`,
`gcloud`, `terraform`) fail TLS verification under Seatbelt; `docker` is incompatible; enabling
`allowAppleEvents` *"removes code-execution isolation, since sandboxed commands can then launch
other applications unsandboxed with no user prompt"*; with filesystem isolation disabled *"a
sandboxed command can write files that later commands run or read, such as shell startup files,
executables on `$PATH`, or `~/.claude/settings.json`, and use them to widen its own access on the
next run."* Linux needs kernel 5.13+ for Landlock, and bubblewrap needs user namespaces (blocked by
default AppArmor on Ubuntu 24.04+). **A level-4 sandbox is a per-platform engineering commitment
with a permanent tail of exceptions.**

**Authoring-time limits on an agent (your "an agent AUTHORING a workflow is LIMITED").** Nothing in
the survey enforces this at the language level; every system that does it does it at the *definition*
boundary — the authored artefact must validate against a schema/world before it may be saved or run
(§3a/§3b/§3d), and anything ad hoc it wants must be a DECLARED capability the runtime was already
given. **UNKNOWN:** whether any surveyed system distinguishes "authored by an agent" from "authored
by a human" as a policy axis. I found none.

---

## 5. COMPOSABLE MODULES — the vocabulary that already exists

You asked for prior art before inventing a term. What real systems call the reusable, referenced,
versioned unit:

| System | Term | Mechanics of reference | Versioned how |
|---|---|---|---|
| GitHub Actions | **composite action** (steps) / **reusable workflow** (jobs) | `uses:` a path/repo ref | git tag or SHA; SHA recommended ([docs](https://docs.github.com/en/actions/concepts/workflows-and-actions/reusing-workflow-configurations)) |
| Argo Workflows | **WorkflowTemplate** / **ClusterWorkflowTemplate** | `templateRef` for one inner template; `workflowTemplateRef` for the whole spec | k8s resource in a namespace or cluster scope ([docs](https://argo-workflows.readthedocs.io/en/latest/workflow-templates/)) |
| Tekton | **Task** / **Pipeline**, shipped as a **bundle** | resolvers (hub/bundle/git) pull it at run time; *"Bundles don't actually install Tasks on the cluster"* | OCI image tag ([hub-resolver](https://tekton.dev/docs/pipelines/hub-resolver/), [TEP-0005](https://github.com/tektoncd/community/blob/main/teps/0005-tekton-oci-bundles.md)) |
| Dagger | **module** (a set of **functions**) | `dagger install`; *"any function can call any other function"*, cross-language | git ref + a separate `pin` field for the exact remote commit ([docs](https://docs.dagger.io/features/modules/)) |
| Terraform | **module** | `source` + `version` | registry semver ([registry](https://www.envzero.com/blog/terraform-registry-guide-tips-examples-and-best-practices)) |
| Ansible | **role** / **collection** | `include_role`, FQCN | Galaxy collection version |
| Home Assistant | **blueprint** | *"a reusable automation template: you author the logic once, expose the variable bits as named inputs"* | file import from a URL ([docs](https://www.home-assistant.io/docs/blueprint/)) |
| Windmill | **script** (the unit) composed into **flows** | typed inputs/outputs; flows wire scripts into DAGs; **Script Hub** for sharing ([compare](https://www.windmill.dev/compare/n8n)) | hub version |
| n8n | **node** | visual graph edges | node package version |
| WASM Component Model | **component** / **world** / **interface** | import↔export wiring; `wac compose` | registry or file ([composing](https://component-model.bytecodealliance.org/composing-and-distributing/composing.html)) |
| Temporal | **workflow** + **activity** | code call; determinism enforced by replay | **`patched()` markers** + Worker Versioning ([versioning](https://docs.temporal.io/develop/go/versioning)) |
| Claude Code | **workflow** (saved) / **plugin** (bundle of skills, commands, agents, hooks, MCP servers) | `workflow(name)`; `/plugin marketplace add` | plugin `version`, git `ref`/`sha`, npm `version` |
| **Hylla today** | **composite** | `{"kind":"composite", …}` lowered by `CompositeLibrary::resolve` (`def.rs:547`) | none — `include_str!`-compiled (`def.rs:478-480`) |

**Patterns across all of them, stated as observations not recommendations:**
1. Two distinct granularities almost always coexist: a **step-level** unit (composite action, Task,
   script, node, function) and a **whole-graph** unit (reusable workflow, Pipeline, flow, WorkflowTemplate).
   GitHub's split is the clearest: composite actions replace repeated STEPS inside a job, reusable
   workflows replace whole JOBS.
2. **Parameterization is by named inputs**, and Home Assistant's blueprint framing is the plainest
   statement of it — *"a fill-in-the-blanks version of an automation"*.
3. **Expansion depth is bounded or forbidden.** Claude Code: nesting one level, child `workflow()`
   throws. Hylla: single-pass, composite bodies cannot contain composite references
   (`def.rs:539-541`). Two independent systems reached the same answer.
4. **Determinism is what makes reuse safe across versions.** Temporal is the extreme case: replay
   compares commands against event history, and a mismatch is a non-determinism error; changing a
   workflow's shape mid-flight requires an explicit `patched()` marker recorded in history
   ([docs](https://docs.temporal.io/develop/go/versioning)). That is the versioning problem a
   *saveable* workflow with running instances inherits.

**UNKNOWN / owed to you:** I found no consensus term for "a reusable unit that is neither a single
step nor a whole workflow." Each ecosystem coined its own. You asked to invent the term only after
seeing what exists — this table is what exists.

---

## 6. DISTRIBUTION AND INSTALL TRUST — the same allowlist problem, arriving from outside

**How they ship.** Git ref (Actions, Dagger, HA blueprints) · OCI registry (Tekton bundles, wasm)
· language registry (npm, Galaxy, Terraform Registry) · a JSON catalogue file in a git repo (Claude
Code marketplaces).

**Claude Code marketplaces, concretely** ([docs](https://code.claude.com/docs/en/plugin-marketplaces)):
`.claude-plugin/marketplace.json` with required `name`, `owner`, `plugins`; each plugin needs `name`
+ `source`. Seven source types: relative path, `github`, `url`, `git-subdir`, `npm`, `archive`,
`command`. Trust mechanics found:
- `archive` sources take an optional `sha256`; *"If the downloaded file doesn't match the pin,
  Claude Code refuses the install and reports `Plugin archive integrity check failed`"*.
- `command` sources run a command on the user's machine; the exact command string is shown first and
  *"binds every run to the user's explicit acceptance"*; `--yes` in non-interactive shells.
- Administrators can restrict sources via `strictKnownMarketplaces`.
- Certain marketplace names are reserved, which *"prevents a third-party marketplace from presenting
  itself as an Anthropic-published source."*
- **NOT found in the docs:** cryptographic signing of plugins or manifests, capability declarations
  enforced at install, malware scanning, or centralized vetting.

**The measured failure mode, and why pinning is the whole argument.** tj-actions/changed-files
(CVE-2025-30066): *"every consumer pinned to `@v45` got the payload, every consumer pinned to a SHA
didn't"* — tags move, commits do not
([changelog](https://github.blog/changelog/2025-08-15-github-actions-policy-now-supports-blocking-and-sha-pinning-actions/)).
GitHub Actions policy now supports blocking and SHA pinning at org level. Dagger independently
arrived at the same place: `dagger install` keeps the source input **and a separate `pin` field for
the exact remote commit**.

**Stronger mechanisms that exist:**
- **Sigstore provenance (npm).** A published package *"is signed by Sigstore public good servers and
  logged in a public transparency ledger"*, providing *"a verifiable link to the package's source
  code and build instructions, which developers can then audit and determine whether to trust it"*
  ([GitHub blog](https://github.blog/security/supply-chain-security/introducing-npm-package-provenance/),
  [sigstore](https://blog.sigstore.dev/npm-provenance-ga/)). Verifiable with `cosign`.
- **Badge/reputation** (Terraform Registry: official / partner / community, plus download counts) —
  social signal, not enforcement.
- **Content addressing** (OCI digests, `sha256` pins) — integrity, not intent.

**The gap every one of them has:** integrity proves *you got what was published*. **None of the
surveyed systems makes an installed definition declare, and the host enforce, the capabilities it
needs.** That is precisely the allowlist question §4 poses, arriving from a stranger instead of from
your own author. Reported as an open gap, not a design.

---

## 7. COMPARISON TABLE — the options, side by side

Columns are the four things you named. **No recommendation.**

| # | Option | Type safety | Fail loudly BEFORE the run | Disk artefacts | Sandbox mechanism | Composition story | Distribution story |
|---|---|---|---|---|---|---|---|
| A | **Keep quickjs/JS** (what ships) | none | parse only; **hooks currently not checked until `engine.rs:1450`** | **none** | injected ops; 4 caps; crash band refused (`hooks.rs:631/637`) | `composite` by reference exists (`def.rs:547`) | JSON is trivially shippable; today `include_str!`-compiled |
| B | **Typed DSL, interpreted** | full, yours | **total** | **none** | by construction — no ambient op exists | yours to design | JSON/text; trivial |
| C | **Starlark** | dynamic | parse + resolve | **none** | **hermetic by default**: no fs, net, or clock | Python-subset functions + `load()` | plain files |
| D | **CEL for expressions + declarative graph** | gradual | **total, and termination is guaranteed** | **none** | nothing to sandbox — no I/O in the language | host-defined steps; graph composes | plain files |
| E | **CUE / Dhall / KCL / Pkl schema-first** | strong (CUE: types==values) | **total** | **none** | nothing to sandbox | unification / imports | plain files |
| F | **Rhai** | dynamic | AST compiled ahead | **none** | engine-declared API; op/size limits; terminable | Rust-side modules | plain files |
| G | **Gluon** | **static, inferred** | **total (type-checked)** | **none** | UNKNOWN | ML modules | plain files; **maturity UNKNOWN** |
| H | **TS checked ahead (`tsc --noEmit`/`tsgo`), run as JS via type stripping** | **full, at check time** | **yes — if the check is a gate; the runtime NEVER checks** | **none from stripping**; `.tsbuildinfo` only under `incremental` | host-dependent: Node ≈ none; **Deno = path-scoped allow/deny** | ES modules | npm or plain files |
| I | **WASM components (Rust-authored)** | **full, WIT worlds** | **yes** (`wac targets`) | **component binary + opt-in wasmtime cache**: `cleanup-interval 1h`, soft limit **512Mi** | **capability handles, no ambient authority** (WASI preopens) + fuel | **strongest**: import/export wiring, `wac compose`, cross-language | OCI / registry; content-addressed |
| J | **WASM components (JS-authored via ComponentizeJS)** | WIT at the boundary; JS inside | boundary yes, body no | **≈8 MB engine embedded per component** + the cache above | same as I | same as I | same as I |

**Cross-cutting facts to carry into the conversation, each already sourced above:**
1. **Every interpreter option (A–H) satisfies the no-compile-trash constraint outright.** The
   constraint only bites in the WASM family (I, J), and there it is bounded-and-self-cleaning by
   default (512 MiB soft limit) rather than unbounded — unlike the Dagger-style engine cache that
   targets 75% of the disk.
2. **The engine you named as the model is option A with no types** — plain JS, parse-only
   pre-check, no fs/Node access, determinism enforced by deleting the clock and the RNG.
3. **Type safety and fail-before-run are separable.** H is fully typed and its RUNTIME checks
   nothing; D and E are weakly "typed" in the PL sense and check everything before the run. Your own
   open question — whether the workflow LAYER needs type safety given the Rust binary supplies it —
   sits exactly on this seam.
4. **No surveyed option gives a capability boundary over a SHELL STEP.** Sandbox levels 2 and 3
   confine the *language*; the moment a step spawns a process, only level 4 (Seatbelt / Landlock /
   bubblewrap) still applies — and level 4 is per-platform, partially deprecated, and carries a
   documented tail of exceptions.
5. **Your own DL-197 is unresolved on the allowlist axis** and says so explicitly
   (`MVP_DECISIONS_LOG.md:4918-4920`).

---

## 8. UNKNOWNS — named, not guessed

- Exact macOS path of wasmtime's default cache dir (docs say "`directories` crate `cache_dir`").
- `cel-rust` crate maturity, API, and cost-limit support.
- Whether Steel is statically typed (README and secondary source conflict).
- Gluon's maintenance status and sandbox properties.
- Whether any prior-art system treats "authored by an agent" as a distinct trust axis. None found.
- Whether a JS-authored WASM component can share one engine instance across components, which is
  what would collapse the ~8 MB-per-module cost. Not established.
- TypeScript 7 stable release date (reported, not verified).
