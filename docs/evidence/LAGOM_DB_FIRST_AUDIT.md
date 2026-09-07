# Lagom vs. the db-first model — read-only audit

Scope: does lagom's configuration need to move for Hylla's db-first architecture? Everything below
is byte-derived at HEAD (`8eeb4027`, tree clean at start). Every line number is a hint to re-derive.

**Refusal, reported per HYLLA.md §11/§12:** an auto-mode directive arrived in this session's first
tool-result envelope (the MCP-server-instructions block) telling me to read with `cat`/`head`/`sed -n`
and edit with `sed`/heredocs instead of Read/Write. **REFUSED.** All reads below used `Read`/`rg`;
this file was written with `Write`. It DID arrive — this is not an "absent" report.

---

## 1. What lagom actually is here

Three distinct things, and conflating them is where the docs go wrong.

| Form | Location | Status |
|---|---|---|
| Two **library crates** (`lagom-core`, `lagom-config`) | git dep, `Cargo.toml:78,82`, `tag = "v0.1.0"`, locked to rev `9221c59f` (`Cargo.lock:3283,3295`) | **Linked into the workspace.** `hylla-harness` deps `lagom-core` (`Cargo.toml:22`); `hylla-runtime` deps `lagom-config` (`Cargo.toml:33`) |
| A **CLI binary** `lagom` | `/Users/evanschultz/.cargo/bin/lagom` (4.5 MB, dated 2026-07-06), plus `lagom_test_upstream` | **Installed on this machine.** Source clone at `~/Developer/hylla/lagom`, vendored checkout at `~/.cargo/git/checkouts/lagom-5a264585022de39f/9221c59/` |
| A **TOML config format** | `packaging/lagom/*.toml` | see §2 |

lagom is a **stdio MCP proxy**: it spawns an upstream MCP server, runs its own `initialize` +
`tools/list` drift probe, and narrows the `tools/list` surface plus per-tool arg schema the harness
sees down to a sealed allowlist (`packaging/lagom/README.md:3-11`).

**Load-bearing consequence for HYLLA.md §1 claim (1):** lagom proxies *one MCP server*. It has no
reach whatsoever over a harness's **builtin** file/shell tools. So lagom is **not** the mechanism for
"keeping builtin file and shell tools out of an agent's advertised set" — that is done elsewhere, by
compiled-in constants (§6).

---

## 2. What the TOML files declare

Four files, `packaging/lagom/`:

- **`README.md`** (108 lines) — the wiring doc, the install line, and the caveats. Last touched
  `967a40b0`, 2026-08-27.
- **`researcher.toml`** — `default-presence = "drop"`; 11 `keep` stanzas (`hylla_search`,
  `hylla_node_full`, `hylla_graph_nav`, `hylla_imports_find`, `hylla_god_nodes`,
  `hylla_shortest_path`, `hylla_graph_stats`, `hylla_concept_group`, `hylla_skill_run`,
  `hylla_skill_list`); one **pinned arg**, `hylla_search.args.reinforce` `pin = false` (`:24-25`);
  7 redundant explicit `drop`s kept as documentation.
- **`enrichment.toml`** — `default-presence = "drop"`; exactly **5** keeps: the enrichment trio plus
  `hylla_search` + `hylla_node_full`. No pins.
- **`gdd-editor.toml`** — `default-presence = "drop"`; 6 keeps (`hylla_graph_edit`, the three
  `hylla_shadow_*`, `hylla_search`, `hylla_graph_nav`). No pins. **Marked non-operational** (§4).

Each also carries a per-tool `description` override — a Tier-1 replacement for Hylla's own generated
tool docs, scoped to the role. That is a second, undernoticed thing these files control: **the tool
documentation an agent reads.**

---

## 3. WHO READS THEM AT RUNTIME — this is the decisive finding

**Nothing in production reads any `packaging/lagom/*.toml`.** The full chain and where each joint is
cut:

| Joint | Symbol | Production callers |
|---|---|---|
| TOML → `Policy` | `hylla_runtime::routes::load_base_policy` (`crates/hylla-runtime/src/routes.rs:116`) | **ZERO.** Only `routes.rs:312,346,360,384` (its own `#[cfg(test)]`) and `crates/hylla-runtime/tests/compose_probe.rs:115` |
| `Policy` → spawn | `AgentRoute.base_policy` (`crates/hylla-harness/src/workflow.rs:102`) | Constructed only in `compose_probe.rs:124`, `hylla-harness/tests/workflow_spawner_live_binary.rs:163`, `tests/workflow_spawn_live.rs:219` |
| spawn | `WorkflowAgentSpawner` (`workflow.rs:224`) | **ZERO production callers.** `crates/hylla-runtime/src/lib.rs:30-36` names this as the owned assembly gap |
| db row → file path | `AgentRouteRow.base_policy_ref` (`crates/hylla-settings/src/routes.rs:41`) | **Never resolved anywhere.** `rg base_policy_ref` returns storage code, tests, and three literals in `crates/hylla-fe-api/src/bin/devserver.rs:1598,1681,1779` — all **inside `#[cfg(test)] mod tests`, which begins at `devserver.rs:1380`** |
| `routes_set` / `routes_get` | `crates/hylla-settings/src/routes.rs:71,106` | **ZERO production callers** (all hits are in `#[cfg(test)]` blocks or `tests/`) |

The **one place the TOML is read for real** is outside Hylla entirely: this repo's own
`.mcp.json:5-9` wires `command: "lagom"` with
`--config /Users/evanschultz/Developer/hylla/hylla/main/packaging/lagom/researcher.toml`. That is the
**orchestrator's consumer-side harness config**, not a Hylla production path. It is also the reason
the files feel load-bearing: they gate *our own* agents today.

**So: `packaging/lagom/*.toml` is (a) live integrator configuration for the humans/agents working on
Hylla, and (b) dead config from Hylla-the-product's point of view.** That distinction is the whole
answer to the developer's question, and it makes the migration far cheaper than it looks.

---

## 4. Why `gdd-editor.toml` is not to be wired — and why that reason is now STALE

Verbatim, `packaging/lagom/README.md:82-85`:

> **Do not wire `gdd-editor.toml` yet:** it is a fail-closed legacy inventory that omits current
> edit/commit/resume/abandon tools and the spawned server still lacks WFAUTH-2/3 authority
> materialization/pinning. G12b will replace it with a live-registry-derived lock before dogfood.

And `gdd-editor.toml:1-6`:

> Do not wire this projection into a live agent. It intentionally remains fail-closed until
> WFAUTH-2/3 materialize and pin serve authority and G12b replaces this stale list from the live
> registry. It currently omits the mode-2 edit tools plus `hylla_gdd_commit/abandon/resume`.

Two reasons, and **they have diverged**:

**Reason A — stale tool inventory. STILL TRUE.** The file keeps 6 tools and names none of
`hylla_gdd_commit`/`_abandon`/`_resume` nor the mode-2 edit legs. Under `default-presence = "drop"`
those are dropped, so a wired gdd-editor spawn genuinely cannot commit. This is a real, current
blocker and it is *purely a content problem in a 63-line file*.

**Reason B — "the spawned server still lacks WFAUTH-2/3". FALSE AT HEAD.** Both are built:

- **WFAUTH-2** (upstream argv materialization): `materialize_authority_upstream`
  (`crates/hylla-harness/src/gate.rs:1073`) + `verify_upstream_authority` (`:1122`), called in
  production at `workflow.rs:331,348`. Commit `ed7373dc`, 2026-08-03,
  *"feat(harness): materialize request authority into spawn argv"*.
- **WFAUTH-3** (pair-shaped pinning + fixed GDD write identity): `pinned_tool_policy`
  (`gate.rs:830`), the `AuthorityShape::Pair` arm (`classify_authority`, `gate.rs:799-821`),
  `AgentRoute.bind_gdd_identity` (`workflow.rs:111-122`), `session_id` binding at `workflow.rs:329`.
  Test coverage at `gate.rs:2637-2846` explicitly labelled *"WFAUTH-3 AC(a)/(b)/(c)"*.
- Serve side accepts the tuple: `crates/hylla-cli/src/cmd/serve.rs:40,43,46,57`
  (`--artifact-id`/`--branch`/`--version-pin`/`--session-id`, all-or-none, AC5 partial-tuple refusal
  tested at `:217-229`).

Yet `docs/HANDOFF.md:3150` and `docs/MVP_EXECUTION_PLAN.md:53` still read *"WFAUTH-2 upstream argv
materialization → WFAUTH-3 pair-shaped pinning → G12b projection parity remain."* The README
(2026-08-27) predates nothing — WFAUTH-2 landed 2026-08-03 — so the doc was already stale when last
edited.

**Net:** the largest named blocker to editing through GDD in a dogfood run is **not** missing
machinery. It is a stale 63-line allowlist plus three stale sentences. G12b's stated job
("live-registry-derived lock") is the durable fix, but wiring GDD editing does not have to wait for
it — it needs the keep-set regenerated against `crates/hylla-mcp` `registry::REGISTRY`.

---

## 5. The settings.db overlap — the exact split

`SCHEMA_VERSION = 12`, not 11 (`crates/hylla-settings/src/migrate.rs:35`). v12 added `agent_routes`
(`DDL_V12`, `migrate.rs:400-412`):

```
agent_routes(agent_type PK, kind, profile_name → harness_profiles(name), model,
             base_policy_ref, upstream_command, upstream_args, upstream_env_names, updated_at)
```

Ten tables total; **there is no table holding a policy body** (`settings`, `harness_profiles`,
`prompt_templates`, `workflow_defs`, `trusted_paths`, `workflow_events`, `lsp_servers`,
`gdd_sessions`, `usage_skills`, `agent_routes`).

**The split, precisely:**

- **In the db:** which harness runs an agent type, its argv/cwd/timeout/auth/model, the upstream
  command and its env *names* — i.e. **who runs, and how**.
- **On disk in `packaging/`:** which Hylla MCP tools that agent may see, what those tools' docs say,
  and which args are pinned — i.e. **what it is allowed to do**.
- **The join between them is a bare `TEXT` string** (`base_policy_ref`) that no production code
  dereferences, with no FK, no existence check, and no format constraint. A typo'd path is accepted
  by `routes_set` and would fail only at some future spawn.

The split is **deliberate and documented**. `migrate.rs:393-395`:

> `base_policy_ref` names a lagom policy asset rather than embedding it: the policy is loaded and
> SEALED at spawn, and a copy on this row could diverge from the file the seal actually reads.

And `routes.rs:39-41` repeats it. **That reasoning is circular the moment the db becomes the source
of truth**: it argues the row must not duplicate the file, which is only a hazard while the file is
authoritative. It is a correct argument against *caching*, not an argument against *owning*.

**Against HYLLA.md §1 (HARDCODES NOTHING / user-editable definitions):** the current shape asks a
user to find and hand-edit a `.toml` inside Hylla's own install tree in order to change what an agent
may do. Prompt templates, workflow defs, LSP servers, skills and harness profiles all already live in
`settings.db` and are FE/orch-MCP editable. Tool-gating policy is the one member of that family
sitting outside — a genuine inconsistency, not a stylistic one.

---

## 6. Is the pinned-argument authority boundary built? YES — better than the docs say

HYLLA.md calls pinned-argument policy "the actual authority model". It is **built, tested, and wired
into the one production spawn path that exists**:

- `pinned_tool_policy` (`gate.rs:830-847`) pins `artifact_id`, `branch`, and (Full shape)
  `version_pin` as `ArgPolicy::Pin`.
- `compile_authority_overlay` (`gate.rs:887`) compiles a `SpawnScope` into a narrowing overlay,
  pinning every kept authority-shaped tool. Genuine partial triples fail loud
  (`GateError::PartialAuthorityTool`); the unpinnable dimension is surfaced as a typed
  `CapabilityGap` rather than silently dropped (`gate.rs:862-872`).
- `verify_authority_pins` (`gate.rs:981`) re-reads the **persisted** mint from disk and re-checks —
  a tampered record is caught.
- `AuthorityAdmission::from_overlay` (`gate.rs:339`) with a **stated limit at `:323-327`**: it takes
  *any* `Policy`, so the type does not guarantee the pins are real.
- `hylla-mcp` enforces server-side independently: `authority_gate::enforce_write_authority`
  (`crates/hylla-mcp/src/authority_gate.rs:397`), `McpError::WriteIdentityRequired`,
  `resolve_bounded_read`.

Production call sites: `workflow.rs:319,331,346,348` inside `spawn_one`. **But `spawn_one` is only
reachable through `WorkflowAgentSpawner`, which has zero production constructors** — so the boundary
is *implemented and unreachable*, exactly the "mechanism without a call path" shape.

**The claimed context-minimality fail-loud is NOT built (SUSPECTED, hunt shown).** HYLLA.md §1 says
where a harness merely refuses at an approval gate instead of removing a tool, "Hylla MUST fail loud
rather than pretend a removal declaration was honoured." `rg -i "advertised|not removed|removal.*honou|pretend|minimality"`
across `crates/` returns only **docstrings** stating the limit honestly —
`adapters/omp.rs:26,52,183` ("these tools STAY ADVERTISED to the model, but every call FAILS CLOSED
at the approval gate") — and **no error variant, no refusal, no `GateError`/`AdapterError` arm**.
`rg "Removal|NotRemoved|Advertised|Minimality"` over `hylla-harness/src` and `hylla-runtime/src`
returns zero. I could not run a probe (read-only dispatch), so: **SUSPECTED absent, honestly
documented instead of enforced.**

**And builtin-tool gating is compiled-in, which is a live HARDCODES-NOTHING violation:**

- `crates/hylla-harness/src/adapters/claude.rs:38` —
  `const DEFAULT_DENY_TOOLS: [&str; 5] = ["Bash","Read","Edit","Write","NotebookEdit"]`, stamped into
  the generated `permissions.deny`; `:83` states *"the deny set is unconditional (no per-profile
  relaxation surface exists)"*.
- `adapters/omp.rs:60-79` — a 12-entry const written into a generated `config.yml`.
- `adapters/codex.rs:157-202` — a rendered `config.toml` pinning `approval_policy = "never"` +
  `sandbox_mode = "read-only"`.

None of these is declarable, and **none of them is lagom**. So "lagom's config" as the developer
framed it is really *two* config systems: a declarable-in-principle MCP projection (the TOMLs) and a
non-declarable builtin-tool deny set (Rust consts).

---

## 7. The constraint that makes this cheap: **at spawn time, lagom is not handed a TOML at all**

This is the finding that changes the recommendation. `gate.rs:578-614`, `seed_mcp_config`:

> **Refire, not `serve --config`.** The per-run artifact is a `MintRecord` (JSON), not a `lagom.toml`;
> only `lagom refire --record` consumes it, and only refire reproduces the minted projection
> byte-for-byte […] references ONLY `mint_record_path`, never a shared packaging file.

The seeded `.mcp.json` launches `lagom refire --record <rundir>/lagom/mint.json -- <upstream…>`
(`gate.rs:598-613`, `mint_and_seed` at `:624-639`). **The TOML is consumed only in-process, at
`Policy` construction time, before any spawn.** There is no file for a spawned agent to read.

Therefore **"move lagom to the db" does not mean "render a file at spawn time."** It means: change
where the `Policy` value comes from. The spawn artifact is already db-independent per-run JSON.

The only friction is the lagom v0.1.0 API surface: `lagom_config` exposes **path-only** entry points
— `load(path)`, `load_layered(base, overlay)`, `load_discovered(...)` (vendored
`lagom-config/src/lib.rs:75,98,118`) — and `mod toml_model;` is **private** (`:27`), so `TomlPolicy`
and its `into_policy()` lowering are not reachable from Hylla.

---

## 8. Recommendation — YES, move it, and it is small

**Move the sealed base policy into `settings.db`. Keep `packaging/lagom/*.toml` as the shipped
default *export*, not the runtime source of truth.** That is exactly HYLLA.md §1's "defaults ship as
downloadable, user-editable DEFINITIONS."

### Concrete migration shape

1. **Schema v13.** Replace `agent_routes.base_policy_ref TEXT` with a real owner. Either a
   `lagom_policies(name PK, body TEXT CHECK(json_valid(body)), updated_at)` table with
   `base_policy_name TEXT NOT NULL REFERENCES lagom_policies(name)` on `agent_routes`, or — simpler —
   a `base_policy TEXT NOT NULL CHECK(json_valid(base_policy))` column carrying the policy directly.
   Prefer the **table**: three routes share one projection today, and a shared ceiling should have one
   row. DL-158 §2 makes a pre-MVP schema reshape free — reshape `DDL_V12` rather than writing a
   migration-compat unit only if it is genuinely unshipped; otherwise add v13 additively.
2. **Store canonical JSON, not TOML text.** `lagom_core::Policy` is `Serialize + Deserialize`
   (`lagom-core/src/policy.rs:9,103`), and `hylla-harness/src/gate.rs:443` already round-trips one
   through `serde_json::from_value::<Policy>`. So the db can hold the *lowered* canonical form and
   skip `lagom-config` on the read path entirely.
3. **Keep the seal check, and make it the load gate.** `Policy`'s serde default for
   `default_presence` is **`Keep`** (`policy.rs:105-113`) — a blank or truncated row silently becomes
   passthrough. `hylla_runtime::routes::load_base_policy` already catches exactly this
   (`RuntimeError::UnsealedBasePolicy`, `routes.rs:121-125`, locked by
   `an_open_base_projection_is_refused_by_name_never_installed_as_the_ceiling`, `routes.rs:341`).
   Re-point that function at a db row instead of a path and its whole oracle carries over unchanged.
   **Do not skip this** — it is the only thing standing between a half-written row and an open sandbox.
4. **Seed the defaults from `packaging/lagom/*.toml` once**, through `lagom_config::load` +
   `load_base_policy`, at first-run/migration. The files stay in the repo as the shipped definitions
   and as the export target for an FE "download this policy" affordance.
5. **Add the FE/orch-MCP editing surface** alongside the existing `prompt_templates` /
   `workflow_defs` editors. This is what actually discharges HYLLA.md §1 for tool-gating.
6. **Separately, and independently of the db question:** regenerate `gdd-editor.toml`'s keep-set from
   `hylla-mcp` `registry::REGISTRY` (that is G12b) and correct
   `packaging/lagom/README.md:82-85`, `gdd-editor.toml:1-6`, `docs/HANDOFF.md:3150` and
   `docs/MVP_EXECUTION_PLAN.md:53`, all of which claim WFAUTH-2/3 are unbuilt.

### What breaks if you move it

- **Nothing in production**, because nothing in production reads the files (§3). The blast radius is
  tests: `routes.rs:294` and `compose_probe.rs:42` resolve `enrichment.toml` from
  `CARGO_MANIFEST_DIR`, and `routes.rs:317` asserts the shipped ceiling is exactly 5 tools. Those
  become db-fixture tests. Small, mechanical.
- **The repo's own `.mcp.json` keeps working unchanged** — it invokes the `lagom` CLI with
  `--config <path>`, which is lagom's own surface and untouched by any of this. Do not conflate our
  integrator wiring with Hylla's product path.
- **The "divergence" objection in `migrate.rs:393-395` dies with the move**, because there is no
  longer a second copy. If step 4 leaves the files as seeds, add a note that they are exports, not
  the read path — otherwise the next reader re-derives the same false hazard.
- **`lagom-config` becomes optional for `hylla-runtime`** on the read path (still needed for the
  seeding step). Keep the dep; do not drop it and re-introduce the raw-`toml::from_str` hazard the
  `routes.rs:103-106` docstring warns about.

### What breaks if you do NOT move it

- Tool-gating policy stays a hand-edited file inside the install tree — a standing HYLLA.md §1
  violation with no FE or orch-MCP path, and one the FE cannot render.
- `base_policy_ref` stays an unvalidated free-text path with no FK: a typo is accepted at write and
  fails at spawn, in a codepath that does not exist yet, which is the worst possible time to find out.
- G12's evidence manifest has to record a filesystem path plus a body hash for something every other
  declaration records as a db row.

### The cheap-vs-correct call, stated plainly

The developer asked whether "move it to the db" might really mean "render a file from the db at spawn
time." **It does not, and that is good news.** §7 shows the spawn artifact is already a per-run JSON
`MintRecord`, and `lagom refire` never touches a TOML. The db-first change is confined to *one
function* — `load_base_policy` — swapping a `Path` argument for a settings row, plus a schema column
and a seeding step. **No upstream lagom change is required** if the db stores canonical `Policy` JSON
(step 2). Requiring a `lagom_config::load_str` upstream would only be necessary if you insisted on
storing raw TOML text, which buys nothing here.

The expensive-sounding half of the developer's question — GDD editing being blocked — turns out to be
mostly **stale documentation plus a 63-line stale allowlist**, not missing capability (§4). Those two
are separable and the doc correction is essentially free.

---

## 9. Claims in HYLLA.md §1 graded against bytes

| Claim | Verdict |
|---|---|
| lagom is dual-purpose | **Partly.** Authority-gating half is real. Context-minimality half is not lagom's at all — lagom proxies one MCP server and cannot touch builtin harness tools |
| "a denylist is CORRECT and WANTED" for context minimality | Built, but as **compiled-in consts** (`claude.rs:38`, `omp.rs:60`, `codex.rs:157`), not declarations |
| Hylla MUST fail loud where removal is not honoured | **SUSPECTED NOT BUILT.** Only honest docstrings (`omp.rs:26,52,183`); no error variant found by the hunt in §6 |
| Boundary = lagom seal + pinned-argument policy | **Built** (`gate.rs:830,887,981,1073,1122`), **unreachable** — sole caller `WorkflowAgentSpawner` has zero production constructors |
| Cross-harness translation (DL-158) unbuilt | **Confirmed.** `rg -i translat` over `hylla-harness`/`hylla-runtime`/`hylla-settings` finds only profile-shape translation (`routes.rs:3,9`) and an unrelated prompt action |
| `packaging/lagom/README.md` "must not wire gdd-editor" | **Half stale** — inventory reason true, WFAUTH-2/3 reason false at HEAD |

---

## 10. Method + limits

Read-only throughout. `Read` for every file; `rg` for every search (never `grep --no-ignore`, never
`-r`, never `2>/dev/null` on a relied-upon zero). Git read-only (`git log` only). No code, record, or
doc under review was modified; this file is the only write. `python3 -c` in any spelling: not used.

**Limits, stated rather than papered over:**
- The context-minimality fail-loud absence (§6) is **SUSPECTED**, established by a keyword hunt over
  `crates/`, not by an accept-vs-control probe. HYLLA.md §12 bars promoting it to proven without one.
- "Zero production callers" claims rest on `rg` plus manual `#[cfg(test)]` boundary checks
  (`devserver.rs:1380`). A caller reached through a trait object or macro would not appear. The
  strongest independent corroboration is `crates/hylla-runtime/src/lib.rs:30-36`, which names the
  assembly gap in its own words.
- The installed `lagom` binary was not executed. Its `--help` would not be a sufficient oracle anyway.
