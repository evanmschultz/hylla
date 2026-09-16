# TYPE_ANY_BAN_AUDIT — the `any` ban, measured

Audit date 2026-09-15. Tree: `/Users/evanschultz/Developer/hylla/hylla/main`, branch `main`, HEAD
`bbfda05d`, clean. Read-only: no file in the repo was modified except this one.

**Instrument discipline.** Every search is `rg` — `grep` here is `ugrep` and silently rejects
`--no-ignore`, so a `grep` absence claim is void (HYLLA §11). Every zero below carries a stated
POSITIVE CONTROL. `stderr` was never suppressed on a search whose zero result is load-bearing.

---

## HEADLINE

| Claim | Verdict |
| --- | --- |
| Explicit `any` in TypeScript, repo-wide | **ZERO** |
| `@ts-ignore` / `@ts-expect-error` / `@ts-nocheck` | **ONE** — `app/src/components/ui/spinner.tsx:9` |
| Is `any` machine-enforced today? | **NO** — the rule is enabled at *warn*, and biome exits 0 on warnings |
| Cost of turning the ban on, today | **0 errors** for `any`; **1 error** if the vendored dirs are also un-excluded |
| Rust stringly-typed fields that are defects | **ZERO** — all are §1 open registries or parse-at-the-boundary wire DTOs |
| Rust `serde_json::Value` public surfaces that are lazy | **ZERO** of 25 (10 `pub fn` + 15 `pub` fields) — all are declaration boundaries |
| A second Rust lens claimed 19 lazy sites + 3 stringly defects | **ALL FOUR REFUTED** on byte-verification — see §3.7 |

**The rule the developer wants is already obeyed. What is missing is the lock.** The whole value of
this ruling is therefore *prospective*: it costs nothing to adopt and it prevents a regression that
nothing currently catches.

---

## 1. TYPESCRIPT — THE MEASURED SURFACE

### 1.1 Population

| Scope | `.ts` + `.tsx` files |
| --- | --- |
| `app/src` | 461 |
| `app/tests` | 24 |
| `app/playwright.config.ts`, `app/vite.config.ts` | 2 |
| `crates/hylla-ingest/tests/fixtures/xfile/ts/*` | 12 — parser FIXTURES, not our code, never compiled |
| `docs/evidence/PB-TOOLS/raw/*.ts` | 7 — vendored third-party evidence snapshots |
| **Ours + vendored FE, live** | **487** |

Biome checks 434 of them. `--config-path` probe with the excludes removed checks **485**. The
delta — **51 files** — is the blind region.

### 1.2 `any` in a type position — ZERO, repo-wide

Searched: `: any` · `as any` · `any[]` · `Array<any>` · `Record<string, any>` · `<any>` · `<any,` ·
`, any>` · `(any` · `any)` · and the unanchored word `\bany\b`, over every `.ts`/`.tsx` in the repo
with `--no-ignore`.

**Result: zero occurrences of `any` as a type.** The ~110 `\bany\b` hits are, without exception:

- English prose in comments and tool docstrings ("before any dev server", "reject any stale
  session", "any moment");
- `expect.any(Function)` — the **Vitest matcher**, `app/src/modules/theme/customThemes.test.ts:1817`,
  not a type;
- the identifier `anyTerm` — `app/src/modules/tabs/lib/useWorkspaceCwd.ts:26`, a variable name;
- the phrase `any-free` in a docstring at `app/src/settings/sections/HarnessSection.tsx:70`, which
  documents a deliberate refusal to cast.

**Positive control on the instrument (required before any zero is reported):** the same `rg`
invocation over the same globs returns **118 matches of `as unknown as` across 33 files**. The tool
searched. The zero is real.

**Positive control on the EXCLUDED region specifically** — the one place a scope error could hide a
hit: `rg` found `@ts-ignore` at `app/src/components/ui/spinner.tsx:9`, which is inside
`src/components/ui/**`. The search demonstrably reaches the biome-blind directories, so the zero
covers them too.

**Second, independent instrument.** `biome lint --only=suspicious/noExplicitAny` over the
un-excluded 485-file tree, run at `error`: `noExplicitAny` does not appear in the diagnostic table
at all. Two instruments, same answer.

### 1.3 Type-suppression comments — ONE

```
app/src/components/ui/spinner.tsx:9:      // @ts-ignore
```

Zero `@ts-expect-error`, zero `@ts-nocheck` in any `.ts`/`.tsx`/`.js`/`.jsx`/`.mjs`/`.cjs`.

Context — the suppression is real and suppresses a real error:

```tsx
<HugeiconsIcon
  icon={Loading03Icon}
  // @ts-ignore
  strokeWidth={2}
```

`@ts-ignore` silences **every** error on the next line and, unlike `@ts-expect-error`, goes stale
silently when the underlying type is fixed. The file is **vendored shadcn** (`components.json` style
`radix-luma`), so `TERAX.md`'s "don't hand-edit, re-run `pnpm dlx shadcn add`" applies — the fix is
`@ts-expect-error` with a reason, or a typed wrapper in `modules/`, not an edit that the next
regeneration discards.

### 1.4 The escape hatch we ACTUALLY use — `as unknown as T`

`any` is absent because the codebase reaches for the double-cast instead. This is materially better
(`unknown` forces narrowing; `any` poisons transitively) but `as unknown as T` is still an
**unchecked assertion**: it defeats the checker at that call site exactly as `as any` would.

**118 occurrences, 33 files.** Split by authorship:

| Authorship | Count | Where |
| --- | --- | --- |
| Hylla-authored | **75** | 49 in `app/tests/e2e/*`, 26 in `app/src/**/*.test.ts(x)` |
| Vendored terax | **43** | includes 43 in **production** paths |

**The load-bearing detail: zero of the 75 Hylla-authored double-casts are in production code.**
Every one is in a `*.test.ts`/`*.spec.ts` — a `HyllaClient` stub, a `Response` stub, or the
`window as unknown as CosmosWindow` seam the Playwright specs use to reach the renderer probe. All
43 production double-casts are inherited from the fork:
`modules/theme/customThemes.ts` (6), `components/ai-elements/chat-code-lezer.ts` (19),
`modules/terminal/lib/rendererPool.ts` (3), `useTerminalSession.ts` (2),
`modules/ai/components/AiChat.tsx` (3), `AiMiniWindow.tsx` (1), `lsp/lib/client.ts` (1),
`tabs/lib/useTabs.ts` (1), `source-control/useSourceControl.ts` (1),
`explorer/lib/iconResolver.ts` (1), `theme/validateTheme.ts` (1),
`ai/store/chatRuntime.ts` (1), `spaces/lib/serialize.test.ts` (1), and test files.

Heaviest single file: `app/tests/e2e/graph-canvas.spec.ts` (17), then
`app/src/modules/theme/customThemes.test.ts` (15), `app/tests/e2e/search.spec.ts` (11),
`app/src/components/ai-elements/chat-code-lezer.ts` (19).

### 1.5 Biome-excluded vs vendored — two different cuts, do not conflate

**Excluded from biome** by `app/biome.json:13-14` — 51 files:

- `app/src/components/ui/**` — **40 files**
- `app/src/components/ai-elements/**` — **11 files**

Plus `vcs.useIgnoreFile: true` (`biome.json:6`), which subtracts anything gitignored.

**Vendored from the terax fork** — a larger and different set. Vendor import commit `2a8c5161`
("feat(app): vendor terax v0.8.5 as FE base"). Of the 461 `.ts`/`.tsx` under `app/src` at HEAD,
**57 are Hylla-authored** (first appearing after the vendor import); the remaining ~404 carry terax
lineage. All 24 files in `app/tests` are ours.

The 57 Hylla-authored `app/src` files:

```
components/ui/slider.test.tsx
features/graph/{ArtifactPane,GraphCanvas,GraphPage,main,NodeDetailPanel,SearchPane}.tsx
features/graph/{sigmaSettings,store,toCosmos,toGraphology,useArtifacts,useFold,useGraphData,useSearch}.ts
features/graph/{store,toCosmos,toGraphology,useFold,useSearch}.test.ts
features/graph/spike/{fpsProbe,generateGraph,useFa2Layout}.ts + {GraphSpike,main}.tsx
features/kanban/{board,useWorkflowEvents}.ts + {board,useWorkflowEvents}.test.ts + {KanbanPage,main}.tsx
features/trust/{gate,store}.ts + gate.test.ts + TrustDialog.tsx
lib/hylla/{client,index,transport,types}.ts + {client,transport}.test.ts
modules/ai/components/{contextChipModel.ts,contextChipModel.test.ts,PlanDiffReview.test.ts}
modules/editor/lib/useDocument.test.ts
modules/explorer/{ExplorerAuthority.test.tsx,lib/useFileTree.test.ts,lib/watch.test.ts}
modules/git-history/GraphRail.test.tsx
modules/theme/{customThemes.test.ts,ThemeProvider.test.tsx}
settings/sections/{AlgoModelsPanel,HarnessSection,PromptTemplatesSection}.tsx
settings/sections/{HarnessSection.test.tsx,ThemesSection.test.tsx}
vite-env.d.ts
```

**Note the mismatch, because it is the actual hole.** `components/ui/**` is biome-excluded *and*
vendored — so the one `@ts-ignore` in the tree sits in the intersection and is invisible to the
error-level rule written to catch it. Meanwhile `ai-elements/chat-code-lezer.ts` is
biome-excluded and holds 19 double-casts nothing lints.

### 1.6 Ambient declarations

One `.d.ts` in `app`: `app/src/vite-env.d.ts`. Contains no `any` (`rg` exit 1, control as above).
`skipLibCheck: true` (`app/tsconfig.json:7`) means `node_modules` `.d.ts` files are unchecked — a
real boundary, but a dependency's internal `any` cannot be legislated by us and is out of scope.

---

## 2. ENFORCEMENT — WHAT ACTUALLY GATES THIS TODAY

### 2.1 `tsc` — strict is on; the src project is checked by NOBODY

`app/tsconfig.json`:

```json
    /* Linting */
    "strict": true,                        // line 18
    "noUnusedLocals": true,                // line 19
    "noUnusedParameters": true,            // line 20
    "noFallthroughCasesInSwitch": true,    // line 21
```

```json
  "include": ["src"],                      // line 27
```

`app/tsconfig.e2e.json`:

```json
  "extends": "./tsconfig.json",            // line 2
  "include": ["tests", "playwright.config.ts", "src/vite-env.d.ts"]   // line 10
```

- **`noImplicitAny` is ON**, via `strict: true` — `strict` is the umbrella flag that enables
  `noImplicitAny`, `strictNullChecks`, `useUnknownInCatchVariables` and the rest. It is not set
  independently anywhere. `tsc --showConfig` reports `"strict": true` and does not expand it.
- **`noImplicitAny` does not catch EXPLICIT `any`.** Biome's own rule documentation states this
  outright: *"TypeScript's `--noImplicitAny` compiler option prevents an implied `any`, but doesn't
  prevent `any` from being explicitly used the way this rule does."* So `strict` is necessary and
  insufficient for the developer's ruling.

**And here is the finding that matters more than the rule severity.** `app/package.json`:

```json
    "test:e2e": "tsc --noEmit -p tsconfig.e2e.json && playwright test",   // line 19
    "check-types": "tsc --noEmit && tsc --noEmit -p tsconfig.e2e.json",   // line 21
    "lint": "biome lint ./src ./tests",                                   // line 22
```

`check-types` is the **only** invocation of `tsc --noEmit` over the root project (`include: ["src"]`).
Searched `.github/`, `app/package.json`, `.claude/`, `HYLLA.md`, `docs/CASCADE_METHODOLOGY.md` for
every caller of `check-types` or `tsc --noEmit`:

| Caller | Runs |
| --- | --- |
| `.github/workflows/ci.yml:188` | `tsc --noEmit -p tsconfig.e2e.json` — **e2e project only** |
| HYLLA §2.1 gate, `step e2e` → `pnpm test:e2e` | `tsc --noEmit -p tsconfig.e2e.json` — **e2e project only** |
| `.claude/agents/cas_fe_build.md:127` (the FE builder persona) | `tsc --noEmit -p app/tsconfig.e2e.json` — **e2e project only** |
| **`check-types`** | **invoked by nothing** |

**`app/src` is therefore type-checked only transitively — whatever the e2e tests happen to import.**
A `src` module no `app/tests/e2e/*.spec.ts` reaches is type-checked by no gate at all. This is a
fourth blind surface, alongside the three HYLLA §2.1 already names.

**Both projects pass at HEAD, measured:** `tsc --noEmit` → exit 0; `tsc --noEmit -p tsconfig.e2e.json`
→ exit 0. Wiring the missing half in costs nothing.

### 2.2 Biome — the rule is ON, at `warn`, which enforces NOTHING

`app/biome.json:44-64`:

```json
  "linter": {
    "enabled": true,
    "rules": {
      "recommended": true,
      ...
      "suspicious": {
        "noControlCharactersInRegex": "off",
        "noArrayIndexKey": "warn",
        "noAssignInExpressions": "warn",
        "useIterableCallbackReturn": "warn",
        "noTsIgnore": "error"
      },
```

**`suspicious/noExplicitAny` is not listed.** It is therefore governed by `"recommended": true`,
which enables it **at its own default severity**. Measured directly from the binary
(`biome explain noExplicitAny`, biome 2.4.16):

```
- Name: noExplicitAny
- Default severity: warn
- This rule is recommended
```

**So the rule is enabled and enforces nothing.** HYLLA §2.1 already records that biome exits 0 on
warnings, and that `--error-on-warnings` is deliberately NOT set because `app/tests/e2e/kanban.spec.ts`
emits a warn-level `noNonNullAssertion` at HEAD and would redden the tier immediately. Re-derived and
confirmed: this ruling cannot ride on `--error-on-warnings`; it needs the rule promoted by name.

`noTsIgnore` **is** at `error` (`biome.json:63`) — and it does not fire on the one `@ts-ignore` in the
tree, because of the excludes. Measured, and this is the exact demonstration:

```
$ biome lint --only=suspicious/noTsIgnore --reporter=summary ./src ./tests
Checked 434 files. No fixes applied.        exit=0

$ biome lint --only=suspicious/noTsIgnore ./src/components/ui/spinner.tsx
Checked 0 files.                            exit=1
  × No files were processed in the specified paths.
  i These paths were provided but ignored:
  - ./src/components/ui/spinner.tsx
```

An error-level rule, a real violation, and **zero files checked**. The exclusion is not a nuance; it
is the failure.

### 2.3 Verdict

**Nothing enforces the developer's ruling today.** `strict` catches implicit `any` only. The rule
that catches explicit `any` is on at `warn` and biome exits 0. The rule that catches `@ts-ignore` is
at `error` but is aimed away from the only file that violates it. And the type-check over `src` is in
no gate at all.

The codebase is clean by *discipline*, not by *construction* — precisely the state HYLLA §3 calls a
guarantee nobody has watched fail.

---

## 3. THE RUST ANALOGUE

`any` has no direct Rust spelling. The escape hatches that do the same job are: `Box<dyn Any>` +
downcast, `serde_json::Value` used as a payload type, and `String` where an enum belongs.

**Positive control:** `rg 'serde_json'` over `crates` + `xtask` returns matches in 48 files. The
instrument searched.

### 3.1 Totals — `crates/` + `xtask/` (excludes `target/`)

| Category | Occurrences | Files |
| --- | --- | --- |
| `serde_json::Value` (all uses) | 88 | 48 |
| `dyn Any` / `std::any::Any` / `downcast*` | 66 | 18 |
| `Map<String, Value>` / `BTreeMap<String, Value>` | 7 | 6 |
| Stringly-typed `pub <enum-ish>: String` | 24 | 16 |

### 3.2 `Map<String, Value>` — all 7, each classified

```
crates/hylla-workflow/src/engine.rs:905     type Outputs = Arc<Mutex<BTreeMap<String, Value>>>;
crates/hylla-workflow/src/def.rs:464        map: &serde_json::Map<String, Value>
crates/hylla-workflow/src/def.rs:505        map: &serde_json::Map<String, Value>
crates/hylla-mcp/src/lib.rs:3187            Arc<serde_json::Map<String, Value>>
crates/hylla-mcp/src/tools/admin_workflows.rs:44   pub definition: BTreeMap<String, Value>
crates/hylla-harness/src/adapters/mod.rs:374      fn mcp_servers(seed: &Value) -> Result<Map<String, Value>, _>
crates/hylla-harness/src/adapters/codex.rs:200    fn render_config_toml(servers: &Map<String, Value>)
```

**LEGITIMATE-BOUNDARY: 7 of 7.** Every one sits on a boundary HYLLA §1 *requires* to accept arbitrary
user JSON:

- `hylla-workflow/def.rs` and `admin_workflows.rs` carry the **workflow definition** — §1 rules that
  no workflow may be compiled in, that hook kinds are an OPEN registry supplied by the definition,
  and that judge/fusion must be composable definitions. A concrete Rust struct here would be the
  violation.
- `engine.rs:905 Outputs` holds **step outputs**, whose shape is whatever the user's declared agent
  emitted. Unknowable at compile time by construction.
- `hylla-harness/adapters` carries the **MCP config seed** — §1: "nothing about harnesses is compiled
  in; a new harness needs a definition, never a recompile."

**LAZY: 0 of 7.** Ratio 7:0.

### 3.3 Public `serde_json::Value` surfaces

```
crates/hylla-fe-api/src/dto.rs:484                pub payload: serde_json::Value
crates/hylla-mcp/src/tools/admin_workflows.rs:44  pub definition: BTreeMap<String, Value>
crates/hylla-fe-api/src/bin/devserver.rs:1683     -> Result<Json<Option<serde_json::Value>>, _>
crates/hylla-workflow/src/engine.rs:905           type Outputs = …BTreeMap<String, Value>
```

Remaining `-> serde_json::Value` hits are test helpers
(`hylla-test-support/src/fixture_server.rs:266`, `hylla-cli/tests/workflow_run_executes.rs:196`,
`hylla-mcp/src/tools/search.rs:845`, `devserver.rs:2978`) — not API.

`dto.rs:484 pub payload` is the **workflow event payload** on the FE contract. DL-311 rules that
event NAMES come from the declaration and that the engine holds no event→action table; the payload is
definition-shaped. **LEGITIMATE.** All four public surfaces are legitimate; **0 lazy**.

### 3.4 `dyn Any` / downcast — 66 occurrences, 18 files

These are overwhelmingly `std::error::Error::source()` downcasts — the idiomatic way to recover a
typed cause across an `anyhow`/boxed-error boundary, not a type escape. Representative, from the
workspace-excluded Tauri crate:

```
app/src-tauri/src/hylla.rs:700   .downcast_ref::<hylla_storage::StorageError>()
app/src-tauri/src/hylla.rs:708   source.downcast_ref::<LibsqlError>()
app/src-tauri/src/hylla.rs:762   err.downcast_ref::<hylla_config::ConfigError>()
app/src-tauri/src/hylla.rs:915   source.downcast_ref::<LibsqlError>()
```

This is in tension with HYLLA §8's "branch typed variants, never string-match" only in spirit — it
branches on a *type*, which is the correct discipline. **Not a defect; flagged as the one category
worth a design conversation rather than a rule.**

### 3.5 Stringly-typed fields — 24, and ZERO are defects

All 24 `pub <enum-ish>: String` in `crates/`:

```
hylla-search/src/analytics/endpoint.rs:36     pub kind: String
hylla-search/src/analytics/god_nodes.rs:151   pub kind: String
hylla-fe-api/src/dto.rs:284                   pub kind: String
hylla-ingest/src/parser.rs:103,138            pub kind: String
hylla-settings/src/routes.rs:34               pub kind: String
hylla-settings/src/prompt_group.rs:72,74      pub node_type: String, pub action: String
hylla-settings/src/granularity.rs:54          pub node_type: String
hylla-settings/src/prompt.rs:29,31            pub node_type: String, pub action: String
hylla-config/src/prompts.rs:115               pub action: String
hylla-mcp/src/tools/search.rs:402             pub kind: String
hylla-mcp/src/tools/enrich.rs:267             pub kind: String
hylla-mcp/src/tools/read.rs:64                pub kind: String
hylla-mcp/src/tools/gdd.rs:1421,1709          pub kind: String
hylla-mcp/src/tools/link.rs:94                pub kind: String
hylla-mcp/src/tools/analytics.rs:82           pub kind: String
hylla-mcp/src/tools/admin_prompts.rs:46,48,60,62   pub node_type/action: String
hylla-mcp/src/tools/admin_routes.rs:41        pub kind: String
```

**Every `kind` field is the node's STRUCTURAL KIND**, byte-verified at the source of truth:

```
crates/hylla-model/src/node.rs:321   /// Structural kind (e.g. `code.Function`, `doc.Section`).
crates/hylla-model/src/node.rs:322   pub kind: SmolStr,
```

DL-195 rules node-type coverage is defined over the **USER-DECLARED** semantic kinds, never a
compiled enum. `dto.rs:282-283`, `link.rs:93`, `gdd.rs:1420` and `gdd.rs:1708` all say "Structural
kind" in their own docstrings.

`node_type` / `action` are the prompt-template key halves — DL-253 keys templates on
node-type × action × PROFILE with a user-named vocabulary. `routes.rs:34` / `admin_routes.rs:41` are
harness kind labels; `app/src-tauri/src/settings_cmds.rs:720-721` documents its twin as *"Harness kind
label, kept verbatim (no compiled vocabulary)."*

**REQUIRED-OPEN: 24 of 24. LAZY: 0.** Compiling any of these into an enum would be a §1 violation —
HYLLA is explicit that a compiled constant a user cannot override by declaration is a violation *even
when its value is the one we want* (DL-196, DL-197).

### 3.6 `app/src-tauri` — workspace-excluded, swept separately

```
settings_cmds.rs:74    pub mcp_seed: Option<serde_json::Value>   LEGITIMATE (MCP config seed)
settings_cmds.rs:630   definition: serde_json::Value             LEGITIMATE (workflow definition)
settings_cmds.rs:645   definition: serde_json::Value             LEGITIMATE (workflow definition)
settings_cmds.rs:684   -> Result<Option<serde_json::Value>, _>   LEGITIMATE (definition read-back)
settings_cmds.rs:703   -> Result<Option<serde_json::Value>, _>   LEGITIMATE (definition read-back)
settings_cmds.rs:1322,1428                                       test helpers
modules/theme.rs:24    use serde_json::Value                     theme JSON boundary
```

Stringly-typed in `src-tauri`:

```
settings_groups.rs:29  pub action: String    REQUIRED-OPEN (DL-253 template key)
settings_cmds.rs:103   pub action: String    REQUIRED-OPEN (DL-253 template key)
settings_cmds.rs:721   pub kind: String      REQUIRED-OPEN (documented: no compiled vocabulary)
trust.rs:38            pub kind: String      CANDIDATE — "dir"/"repo", a genuinely closed wire set
modules/git/types.rs:88   pub status: String            CANDIDATE — vendored terax
modules/git/types.rs:122  pub kind: String, // "local" | "worktree"   CANDIDATE — vendored, closed set
```

**Three candidates, all minor, two of them vendored.** `git/types.rs:122` is the clearest: a comment
enumerating exactly two legal values is an enum that was not written. None is load-bearing.

### 3.7 A second Rust lens was run — and three of its findings REFUTE on re-derivation

A delegated read-only sweep covered the same ground independently. Its enumeration is more complete
than §3.1-3.6 and is folded in above where it agrees. It raised **four substantive claims that
disagree with this audit. All four were byte-verified, and all four fail.** Recorded because a
finding relayed unverified is the failure mode HYLLA §5 exists to stop.

**REFUTED 1 — "19 LAZY sites: `serde_json::Value` used as an ad-hoc SQL bind-parameter union in
`hylla-storage-libsql` (12), `hylla-audit` (4), `hylla-settings` (2); fix is to use `libsql::Value`."**
The type at every one of those sites **is already `libsql::Value`.** Imports, read directly:

```
crates/hylla-audit/src/lib.rs:43        use libsql::{Builder, Connection, Database, TransactionBehavior, Value, params};
crates/hylla-storage-libsql/src/reads.rs:33   use libsql::{Connection, Row, Value};
crates/hylla-settings/src/event_log.rs:22-23  use libsql::{Row, Value};
                                              use serde_json::Value as Json;
crates/hylla-settings/src/harness.rs:25-26    use libsql::{Row, Value};
                                              use serde_json::Value as Json;
```

The helper bodies confirm it — `crates/hylla-audit/src/lib.rs:1385-1401` constructs
`Value::Text`, `Value::Integer`, `Value::Null`, which are **`libsql::Value` variants**;
`serde_json::Value` has `String`/`Number`/`Null` and no `Text` or `Integer`. `hylla-settings`
disambiguates the two in adjacent lines precisely so this cannot be confused. **The recommended fix
is the code that is already there.** The lens grepped bare `Value` and attributed `libsql::Value` to
`serde_json`. Lazy count from this cluster: **0**.

**REFUTED 2 — "`devserver.rs:968,996` trusted-path `kind: String` is a closed allow/deny set; a typo
currently reaches the trust store; most consequential stringly field found (DL-14 safety)."**
The coordinates are right and my own §3.5 sweep missed them (it searched `pub kind: String`; these
fields are private). But the defect is not there. Read at
`crates/hylla-fe-api/src/bin/devserver.rs:963-989`:

```rust
/// `{ "path", "kind": "dir|repo", "decision": "trusted|denied" }` for
/// `POST /trust_set`.
#[derive(Deserialize)]
struct TrustSetReq { path: String, kind: String, decision: String }

/// `POST /trust_set`: records a trust decision; echoes the stored decision.
/// Malformed `kind`/`decision` = 400 before any write.
async fn trust_set(...) -> Result<Json<TrustDecisionResp>, SettingsHttpError> {
    let kind = parse_trust_kind(&req.kind)?;          // :978
    let decision = parse_trust_decision(&req.decision)?;
    let _write = state.write_lock.lock().await;
    state.settings.trust_set(req.path.as_str(), kind, decision).await?;   // :984
```

`parse_trust_kind` runs at `:978`, the write at `:984`. **A typo cannot reach the trust store**; it
is a 400 before the lock is even taken, exactly as the docstring states. `TrustSetReq` is a
`Deserialize` wire DTO and `TrustRow` a `Serialize` one — `String` at the JSON edge, narrowed
immediately, is parse-at-the-boundary done right. Not a defect.

**REFUTED 3 and 4 — "`hylla-settings/src/routes.rs:34` and `hylla-mcp/src/tools/admin_routes.rs:41`
`kind: String` is a closed compiled set (claude|codex|omp) validated late; should be an enum."**
The code says the opposite, at the field itself
(`crates/hylla-settings/src/routes.rs:24-34`):

```rust
/// hold one would mint the compiled-in policy HYLLA.md §1 forbids, or a second
/// source of truth for something `harness_profiles` or the sealed policy
/// already owns.
pub struct AgentRouteRow {
    pub agent_type: String,
    /// Harness kind label, kept verbatim: no compiled vocabulary decides which
    /// kinds exist (HYLLA.md §1), and it is NOT derivable from the profile —
    /// `harness_profiles` stores no kind.
    pub kind: String,
```

And the error the lens cited as evidence of late validation actually states the open-set design
(`crates/hylla-runtime/src/lib.rs:573-576`): *"A route's declared `kind` names no harness adapter
**this build ships**."* That is §1 working — a new harness needs a definition, never a recompile.
**Minting the proposed enum would be the DL-196 violation**, "a compiled constant a user cannot
override by declaration is a violation even when its VALUE is the one we want." REQUIRED-OPEN, as
classified in §3.5.

**What the second lens contributed that HOLDS**, re-derived and adopted above:

- **Zero `std::any::Any` / `dyn Any` / `Box<dyn Any>` as an escape hatch** in `crates/`. The 36
  `downcast_ref` sites are `anyhow::Error` typed-cause recovery, plus a handful of `catch_unwind`
  panic payloads (`hylla-fe-api/src/api.rs:2631,2633`, `hylla-llm/src/prompts/mod.rs:882`) where
  `Box<dyn Any>` is std's own signature and unavoidable.
- **`xtask/` holds zero `serde_json::Value` sites** — it uses `toml::Value` for manifest walking, a
  genuine TOML boundary.
- **`crates/hylla-findings/src/sarif.rs` exposes zero `Value`-typed signatures** — the SARIF property
  bag, the classic dumping ground, is fully structured here.
- **`status` / `severity` / `level` / `mode` / `event` / `role` as `String`: instrumented zero.**
  Those are already enums (`OutcomeStatus` at `hylla-harness/src/outcome.rs:96`, `HookKind` at
  `hylla-workflow/src/hooks.rs:71`).
- **`crates/hylla-config/src/cascade.rs:54 pub fn resolve_raw -> Resolved<Value>`** is the one public
  surface worth scrutiny: a typed `resolve::<T>` exists beside it, making `resolve_raw` a genuine
  opt-out whose callers are worth an audit. Noted as a follow-up, not a finding.

### 3.8 Rust verdict

**The Rust tree has no `any`-equivalent laziness worth a cleanup wave — and the one report that
claimed otherwise does not survive re-derivation.** Loose typing clusters exactly on the boundaries
§1 *requires* to be open: workflow definitions, harness declarations, MCP seeds, hook I/O, agent step
outputs, and the user-declared node kinds and template keys of DL-195/DL-253. SQL binding uses the
correct closed `libsql::Value`. Wire DTOs narrow at the boundary and fail loud with a 400.

Lazy count, after adjudication: **0 confirmed.** The Rust half of this ruling is a **guard against
future drift**, not a remediation backlog.

**Scope correction to §3.5:** that sweep matched `pub <name>: String` and therefore missed private
wire-DTO fields. Widening the pattern surfaces them; the three so surfaced
(`devserver.rs:968,996,1711`) are all parse-at-the-boundary or REQUIRED-OPEN, so the "0 defects"
verdict is unchanged, but the *count* of stringly fields is larger than 24 and was not exhaustively
enumerated.

---

## 4. WHERE THE RULE SHOULD LIVE

### 4.1 Proposed decisions-log entry

Highest existing entry is **DL-334** (`docs/MVP_DECISIONS_LOG.md:13296`). The new entry is **DL-335**.
Proposed text, matching the surrounding register:

---

```markdown
## DL-335 · THE TYPE SYSTEM IS NOT OPTIONAL — `any` IS BANNED IN EVERY LANGUAGE, AND THE BAN IS MACHINE-CHECKED (dev-ruled 2026-09-15)

**Widens HYLLA §8 and §9. Supersedes nothing; DL-195, DL-196, DL-253 and DL-311 bound its reach.**

1. **`any` is FORBIDDEN in TypeScript — explicit or implicit, production or test, ours or touched
   vendored code.** `: any`, `as any`, `any[]`, `Array<any>`, `Record<string, any>` and `any` in any
   generic position are all the same defect. The answer is `unknown` plus a narrowing check, or the
   concrete type. **`strict` is necessary and insufficient**: `noImplicitAny` stops an INFERRED
   `any` and does nothing about one a developer wrote, which is the one this rule is about.
2. **`@ts-ignore` is FORBIDDEN outright; `@ts-expect-error` is permitted only with a reason on the
   same line.** The difference is the whole point: `@ts-ignore` silences every error on the next line
   and goes STALE SILENTLY when the type is fixed, while `@ts-expect-error` fails loud the moment it
   stops being needed. A suppression that cannot fail is a suppression nobody will ever remove.
   `@ts-nocheck` is forbidden with no exception.
3. **`as unknown as T` is an UNCHECKED ASSERTION and is bounded, not blessed.** It is better than
   `as any` — `unknown` does not propagate — but at its call site it defeats the checker identically.
   It is permitted in test doubles and at a measured external seam (a `window` probe, a library whose
   published types are wrong), and it is a FINDING in production code that had a typed alternative.
   Measured at this ruling: 118 occurrences, **zero of them in Hylla-authored production code**. That
   is the bar to hold, not a budget to spend.
4. **The Rust analogue is NOT a ban on `serde_json::Value`, and reading it as one would break §1.**
   The rule is: **a type that could be concrete MUST be concrete.** `Value`, `Box<dyn Any>` and
   `String`-where-an-enum-belongs are permitted ONLY at a boundary that must accept what the user
   declared — workflow definitions, hook arguments, harness/MCP config seeds, agent step outputs, and
   the user-declared node kinds and template keys of DL-195/DL-253. **At such a boundary an open type
   is REQUIRED, and compiling it into an enum is a §1 violation even when the value is the one we
   want (DL-196).** Everywhere else it is the defect this ruling names. Measured at this ruling by
   two independent lenses: all 25 public `Value` surfaces (10 `pub fn`, 15 `pub` fields), every
   production `Map<String, Value>`, and every stringly-typed field examined are boundary-legitimate
   or narrowed at the wire before any write. **Confirmed lazy count: ZERO.** SQL binding already uses
   the closed `libsql::Value`; `std::any::Any` as an escape hatch does not appear at all.
5. **A rule nobody can fail is not a rule.** `suspicious/noExplicitAny` ships at `warn` and biome
   exits 0 on warnings, so the ban was unenforced at the moment it was ruled. It is promoted to
   `error` by name; `app/biome.json`'s `includes` stops excluding `src/components/ui/**` and
   `src/components/ai-elements/**`, because an error-level rule aimed away from the only file that
   violates it checks ZERO files and reports green; and `pnpm check-types` joins the gate, since
   `tsc --noEmit` over the `src` project is today invoked by NOTHING and `app/src` is type-checked
   only through whatever the e2e specs happen to import.
6. **Vendored code is in scope on touch, never on sight.** A regenerated shadcn or ai-elements file
   is not hand-edited (`TERAX.md`); where its published types are wrong the fix is a typed wrapper in
   `modules/`, and the suppression that remains is `@ts-expect-error` with its reason.

*Falsifiable: any `any` in a type position in a `.ts`/`.tsx` file; a `@ts-ignore` or `@ts-nocheck`
anywhere; a `@ts-expect-error` with no reason on its line; `noExplicitAny` at any severity below
`error`; a biome `includes` entry excluding a directory from the lint that the ban depends on; a
gate that does not run `tsc --noEmit` over the `src` project; an `as unknown as` in Hylla-authored
production TypeScript; a `serde_json::Value`, `Box<dyn Any>` or stringly-typed field at a site that
is not a user-declaration boundary.*
```

---

### 4.2 Proposed `HYLLA.md` §8 addition

Insert after the Errors bullet (currently `HYLLA.md:952-953`), as a sibling bullet:

```markdown
- **A TYPE THAT COULD BE CONCRETE MUST BE CONCRETE (DL-335).** `serde_json::Value`, `Box<dyn Any>`
  and `String`-where-an-enum-belongs are permitted ONLY where the value is whatever the USER
  DECLARED — workflow definitions, hook arguments, harness and MCP config seeds, agent step outputs,
  and the user-declared node kinds and template keys of DL-195/DL-253. **At those boundaries an open
  type is REQUIRED and an enum would be the violation (DL-196).** Everywhere else an open type is the
  defect: model the shape, or say in a `WHY` at the site which declaration makes it unknowable.
  A `downcast_ref` on an error `source()` is typed branching and is fine; a `downcast` used to
  recover a shape the signature should have carried is not. *Falsifiable: a `Value`, `dyn Any` or
  stringly-typed enum field at a site no user declaration reaches; an open type with no `WHY` naming
  its boundary.*
```

### 4.3 Proposed `HYLLA.md` §9 addition

Insert after the Error-surfaces bullet (currently `HYLLA.md:1011`):

```markdown
- **`any` IS BANNED — EXPLICIT OR IMPLICIT, SRC OR TESTS, OURS OR VENDORED-AND-TOUCHED (DL-335).**
  `: any`, `as any`, `any[]`, `Record<string, any>`, `any` in any generic position: same defect. Use
  `unknown` plus a narrowing check, or the real type. **`strict: true` does NOT cover this** — it
  stops an INFERRED `any` and says nothing about one a developer wrote. `@ts-ignore` and
  `@ts-nocheck` are forbidden; `@ts-expect-error` is permitted only with a reason on its line,
  because it fails loud when it stops being needed and `@ts-ignore` goes stale in silence.
  **`as unknown as T` is an unchecked assertion, bounded not blessed**: fine in a test double or at a
  measured external seam, a FINDING in production code that had a typed alternative.
  **The lint that enforces this runs at `error` and over the WHOLE tree** — a rule at `warn` enforces
  nothing (biome exits 0 on warnings), and an `includes` exclusion aims an error-level rule at zero
  files while reporting green. A vendored file is fixed by a typed wrapper in `modules/`, never by a
  hand-edit a regeneration discards. *Falsifiable: an `any` in a type position; a `@ts-ignore`; a
  reasonless `@ts-expect-error`; `noExplicitAny` below `error`; a lint scope that excludes a
  directory the ban covers.*
```

---

## 5. THE MACHINE CHECK — SMALLEST REAL GATE CHANGE, AND WHAT GOES RED TODAY

### 5.1 The change, in four edits

**(1) `app/biome.json:58-64` — promote the rule by name.** `--error-on-warnings` is the wrong lever:
HYLLA §2.1 records it would redden the tier immediately on an unrelated `noNonNullAssertion`, and it
would diverge from the `lint` script that CI matches byte for byte.

```json
      "suspicious": {
        "noControlCharactersInRegex": "off",
        "noArrayIndexKey": "warn",
        "noAssignInExpressions": "warn",
        "useIterableCallbackReturn": "warn",
        "noTsIgnore": "error",
        "noExplicitAny": "error"
      },
```

**(2) `app/biome.json:9-15` — delete the two exclusions.** Without this, edit (1) is decoration: the
one file in the tree that violates the companion rule is in the excluded set, and biome reports
`Checked 0 files` on it.

```json
    "includes": [
      "src/**/*.ts",
      "src/**/*.tsx",
      "tests/**/*.ts"
    ]
```

**(3) `.github/workflows/ci.yml:187-188` — type-check the `src` project too.** One line. This closes
the blind surface in §2.1, independent of the `any` question.

```yaml
            - name: type-check
              run: node_modules/.bin/tsc --noEmit && node_modules/.bin/tsc --noEmit -p tsconfig.e2e.json
```

**(4) `HYLLA.md` §2.1 `step e2e`** — the gate's FE tier follows CI, so `pnpm check-types` joins it.

**No xtask check is needed for TypeScript.** Biome already parses every file and already runs in
`frontend-static`; a hand-rolled `rg`-based xtask guard would be a worse oracle (it cannot tell
`expect.any(Function)` or the identifier `anyTerm` from a type — this audit had to discriminate all
three by hand) and would duplicate a tool that is already wired.

### 5.2 WHAT GOES RED TODAY — the number

Measured with a probe config (`includes: ["**/*.ts","**/*.tsx"]`, both rules at `error`,
`recommended: false`) run over `./src ./tests` from `app/`:

```
Checked 485 files in 58ms.

  Rule Name                       Diagnostics
  lint/suspicious/noTsIgnore      1 (1 error)

Found 1 error.   exit=1
```

| Change | Goes red today |
| --- | --- |
| `noExplicitAny` → `error`, current narrowed scope | **0** |
| `noExplicitAny` → `error`, **excludes removed** | **0** |
| Removing the excludes, with `noTsIgnore` already at `error` | **1** — `app/src/components/ui/spinner.tsx:9` |
| `tsc --noEmit` over `src` wired into CI | **0** (exit 0 at HEAD, measured) |
| `tsc --noEmit -p tsconfig.e2e.json` | **0** (exit 0 at HEAD, measured) |
| **TOTAL to go green** | **1 line, in 1 vendored file** |

The probe also reported 16 `suppressions/unused` warnings. **Those are an artifact of the probe, not
a finding** — the probe set `recommended: false`, so the rules that the tree's 16 legitimate
`biome-ignore` comments suppress were themselves disabled, which makes each comment look unused. They
do not appear under the real config and are not part of the cost.

**Fixing the one error** — replace `// @ts-ignore` with `// @ts-expect-error <reason>` at
`spinner.tsx:9`, or lift `strokeWidth` into a typed wrapper so no suppression is needed. Note the
file is regenerated shadcn, so the wrapper is the durable fix.

### 5.3 The Rust guard — and the three blind spots that would silently void it

The natural lever is `clippy.toml` + `disallowed_types`. **There is no `clippy.toml` in the repo**
(`rg --files --glob 'clippy.toml' --glob '.clippy.toml'` → exit 1; positive control: the same
invocation pattern found `app/biome.json` earlier in this audit). The workspace lint table is one
entry:

```toml
Cargo.toml:94   [workspace.lints.clippy]
Cargo.toml:96   uninlined_format_args = "warn"
```

**Do NOT add `disallowed_types` for `serde_json::Value`.** §3 measured the ratio at 7:0
legitimate-to-lazy — a deny would fire entirely on sites HYLLA §1 *requires* to be open, and every
one would need an `#[allow]`. A guard whose every firing is a false positive trains people to
suppress it. The honest Rust enforcement for DL-335 is **§8 prose plus the falsifier**, reviewed by
the QA lenses, until a measured lazy population exists to guard against.

**If a guard is later added, three blind spots must be closed first — all measured here:**

1. **5 crates carry no `[lints]` section**, so a `[workspace.lints]` deny never reaches them:
   `hylla-audit`, `hylla-harness`, `hylla-settings`, `hylla-workflow`, `hylla-findings/fuzz`.
   These are **exactly the four crates that hold the JSON payloads** — workflow definitions, settings
   blobs, harness declarations, audit streams.
2. **`xtask/Cargo.toml` has no `[lints]` either.**
3. **`app/src-tauri/Cargo.toml` has no `[lints]` section and is workspace-EXCLUDED**
   (root `Cargo.toml:5`), so a workspace lint reaches it 0%. It holds 5 of the `Value` sites and 3 of
   the stringly-typed candidates found in §3.6.

A deny added without fixing those would report green over the highest-density region — the same
failure shape as the biome `includes` exclusion, in a second language.

---

## 6. WHAT THIS AUDIT DID NOT ESTABLISH

- **`node_modules` types are unaudited.** `skipLibCheck: true` (`app/tsconfig.json:7`) means a
  dependency's own `any` is never checked. Out of scope and not legislatable by us.
- **No falsifier mutation was run.** This is a measurement pass, not a QA lens. The claim
  "promoting `noExplicitAny` costs 0" rests on two instruments agreeing (`rg` and `biome`), not on
  an executed break-and-restore.
- **The `as unknown as` classification is authorship-based, not semantic.** Each of the 43 vendored
  production double-casts may or may not have a typed alternative; none was individually assessed.
- **`app/src-tauri` was swept directly** for the categories in §3.6; the second lens covered it too
  and agreed (4 `downcast_ref`, all typed-error recovery; 6 `Value` sites, 0 lazy).
- **The Rust stringly-typed population was not exhaustively enumerated** — see the §3.7 scope
  correction. The *defect count* is zero on everything examined by either lens; the *total count* is
  larger than the 24 `pub` fields listed.
- **`hylla-config::cascade::resolve_raw` callers were not audited.** It is the one public `Value`
  surface with a typed sibling, and whether each caller genuinely needs the raw form is open.
- **No file was modified.** The `@ts-ignore` at `spinner.tsx:9` is still there; the biome and
  tsconfig edits in §5 are proposals, not applied.
