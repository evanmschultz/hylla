# Prompt system — the eleven gaps

Recovered from a lost workflow result and re-verified against the live tree.

Source audit: run `u18a-and-prompt-audit`, `wf_f610274e-815.json`, key `result.prompts`.
It was never written to disk. A later audit looked for it, found nothing, and
recommended calling it nonexistent. It is real. This file is it, re-checked.

Re-verification base: `38317a27`.

---

## The question and the answer

**Is the prompt system done — every node type, summaries, concept mapping?**

**No.**

The storing and editing half works.
Templates live in `settings.db`, keyed by group, node type and action.
The app and MCP both edit them.
A miss fails loud; one profile never borrows another's body.

The half that covers summaries and concepts does not work.
No summary template reaches a spawned agent.
No concept template reaches one either.
The one live concept prompt runs through an HTTP chat call, which DL-193 forbids.

---

## Two registries, not connected

**A — the compiled one.**
`crates/hylla-llm/src/prompts/mod.rs:408` `lookup(PromptKind)`.
26 bodies (`REGISTERED`, `mod.rs:507`), one version tag `v0.1.0` (`mod.rs:376`).
Key is type × action. No profile.
A user cannot override it, so it breaks the first rule in HYLLA §1.
One production caller: `crates/hylla-mcp/src/tools/concepts.rs:887`.
The other 25 bodies have no production caller.

**B — the declared one.**
`prompt_templates(prompt_group, node_type, action, template)`.
Code at `crates/hylla-settings/src/prompt.rs`; DDL at `crates/hylla-settings/src/migrate.rs:107`.
Seeded only from `crates/hylla-workflow/definitions/prompts/workflow.json`
through `crates/hylla-workflow/src/defaults.rs:163`.
That is 9 rows, all in group `workflow`.
No summary body. No concept body. No analogy body.

**C — the taxonomy.**
`crates/hylla-config/src/prompts.rs:58-83`.
Maps raw kinds to semantic kinds and names the required keys.
Its resolver `resolve_node_type` (`prompts.rs:230`) has no production caller.
Only `crates/hylla-ingest/tests/prompt_taxonomy_covers_minted_kinds.rs:192` calls it.

The three use three key formats. Nothing joins them.

---

## The eleven gaps

Each one: what it is, the files, the one observable, ruling needed, current state.

### G1 — Move the bodies into the database and delete the compiled ones

Summary and concept templates are compiled constants a user cannot edit.
They should be seeded rows under a shipped default group.

Files: `crates/hylla-workflow/definitions/prompts/*.json` ·
`crates/hylla-workflow/src/defaults.rs` · `crates/hylla-llm/src/prompts/mod.rs`

Observable: `every_required_taxonomy_key_is_seeded_in_settings`

Ruling: no

**State: OPEN. One blocker cleared.**
`Template.body` is now `Cow<'static, str>` (`mod.rs:331`).
A declared body off `settings.db` is representable at last.
The registry itself is untouched: still 26 compiled bodies, still 9 seeded rows.

### G2 — Give the enrichment agent its declared summarize template

`hylla_enrichment_context` returns the node and its children.
It returns no prompt.
The agent gets nothing per-type from Hylla.

Files: `crates/hylla-enrich/src/handlers/context.rs` ·
`crates/hylla-runtime/src/generation_prompt.rs`

Observable: `enrichment_spawn_task_text_is_declared_template_for_node_kind`

Ruling: no

**State: OPEN.**
Zero occurrences of `template` anywhere in `crates/hylla-enrich/src`.

### G3 — Take the analogy verdict off the chat model

`hylla_link_corpus` looks up the compiled `AnalogyJudge` body and POSTs it to
`/chat/completions`.
DL-193 says every concept generation runs as a spawned harness agent.

Files: `crates/hylla-mcp/src/tools/concepts.rs:879-890` ·
`crates/hylla-concept/src/analogy/verdict.rs`

Observable: `link_corpus_issues_no_chat_completions_request`

Ruling: **YES — see "Two rulings owed", below.**

**State: OPEN and BLOCKED.**
`concepts.rs:887-890` is unchanged.
A follow-up unit (`G9-VERDICT`, run `wf_f97593e1-3b6`) returned BLOCKED:
three runtime seams are missing and one needs the ruling first.

### G4 — Give concept extract, refine and cross-artifact their templates

The concept tools supply no prompt to the agent that runs them.

Files: `crates/hylla-mcp/src/tools/concepts.rs:643-696`

Observable: `concept_extract_spawn_receives_declared_extract_template`

Ruling: no

**State: OPEN.**
`ConceptExtractReadyOutput` (`concepts.rs:605-614`) carries `ready`,
`summary_frontier_remaining` and `already_marked`. No template field.

### G5 — Choose a profile at ingest

DL-253 says a profile is chosen at ingest.
No ingest surface takes one.

Files: `crates/hylla-ingest` · `crates/hylla-cli/src/cmd/ingest.rs` · the MCP ingest tool

Observable: `ingest_profile_selects_group_and_unknown_profile_refuses`

Ruling: no

**State: OPEN.**
`ProfileName` exists and is solid (`crates/hylla-settings/src/profile_name.rs`).
It reaches workflow, runtime, fe-api and the app.
It reaches no ingest surface: zero hits for `profile` or `prompt_group`
across all 39 files of `crates/hylla-ingest/src`.

### G6 — Settle the fence shape

Two contracts disagree about where the fence lives.
One of them is dead code.

Files: `crates/hylla-llm/src/prompts/render.rs` ·
`crates/hylla-runtime/src/generation_prompt.rs`

Observable: `custom_body_with_unfenced_slot_refused_at_render`

Ruling: **YES — see "Two rulings owed", below.**

**State: OPEN, ruling first.**

### G7 — Per-language unit and container templates

Many declared units and containers have no body of their own.

Rust: `type_item`, `union_item`, `function_signature_item`;
containers `impl_item`, `foreign_mod_item`.
TS/JS: `arrow_function`, `class_static_block`, the four `*_signature` kinds,
`type_alias_declaration`; containers `internal_module`, `interface_declaration`.
Go: `type_declaration`, `method_elem`. CSS: `rule_set`. TOML: `table`.

Above the file there is nothing at all: no directory, no Go package,
no branch, no artifact.

Files: `crates/hylla-config/src/prompts.rs:58` · `crates/hylla-settings/seed/unit_kind_rules.json`

Observable: `every_unit_kind_rules_unit_and_container_has_required_template`

Ruling: no

**State: OPEN.**
The taxonomy's wildcard row `code.*` (`prompts.rs:73`) has `required = []`.
So an unmapped kind resolves cleanly and no test notices.
That is why `prompt_taxonomy_covers_minted_kinds` passes today and proves nothing here.

### G8 — Markdown, a directory of Markdown, and ebooks

Markdown gets the paper prompt.
`doc.File` maps to `paper` at `prompts.rs:74`, so a Markdown note is asked for
its "thesis, method, and result".

Files: `crates/hylla-config/src/prompts.rs:74` · the seed files

Observable: `markdown_file_resolves_to_markdown_template_not_paper`

Ruling: no

**State: OPEN, and wider than the audit said.**
EPUB does ingest — `crates/hylla-ingest/src/router.rs:22` routes it to the doc pipeline.
The doc builder mints `doc.File` (`builder/doc.rs:347`) and
`doc.Section` (`builder/doc.rs:387`).
So an ebook also lands on the paper prompts.
Meanwhile the five `book.*` rows in the taxonomy (`prompts.rs:79-83`)
and the five book bodies in registry A are **unreachable**:
nothing in `hylla-ingest`, `hylla-doc` or `hylla-model` ever mints a `book.*` kind.

### G9 — Callee and import summaries in the enrichment context

The frontier waits on a node's dependencies, then hands the agent only its
containment children. Waiting and then withholding is pure cost.

Files: `crates/hylla-enrich/src/handlers/context.rs` · the function template

Observable: `caller_enrichment_context_contains_callee_summary`

Ruling: no

**State: HALF CLOSED.**
Imports landed in `38317a27`.
`EnrichmentContext.dependencies` (`context.rs:395`) is filled at `context.rs:454`.
Test: `enrichment_context_carries_the_import_dependency_the_frontier_waited_on`
(`context.rs:637`).
Callees are still open, and they cannot close yet: the `calls` edge does not ship.

### G10 — MCP admin-prompt tests over real stdio

The four `hylla_admin_prompt_*` tools had no tool-level test.

Files: a new integration test in `hylla-cli`

Observable: `admin_prompt_upsert_get_roundtrip_and_miss_refuses_over_stdio`

Ruling: no

**State: CLOSED.**
`crates/hylla-cli/tests/serve_admin_prompt_roundtrip.rs:65`
`serve_admin_prompt_upsert_get_delete_round_trip`
drives the real `hylla serve` binary over stdio and checks four things:
upsert succeeds · get echoes the declared body byte for byte ·
delete reports the row it removed · get after delete returns the typed
`prompt-not-found` error rather than an empty success.
The file name and test name differ from the audit's proposal.
The observable is met.

### G11 — Prove every required prompt is actually used

A registry entry is not a shipped feature.
At G12, each required prompt must be current and on a production call path.

Depends on G1 through G8.

Observable: `g12_every_required_prompt_has_production_call_path`

Ruling: no

**State: OPEN.** No such test exists.

---

## Two rulings owed

### Ruling 1 — where does the fence live?

Two contracts disagree, and one side has zero production callers.

**Side A, the HYLLA §1 wording.**
The fence lives IN the template body, where an editor sees it.
Render fails loud if a custom body interpolates untrusted content outside it.
The enforcer is `checked_render` (`crates/hylla-llm/src/prompts/render.rs:47`).

**Side A is DEAD CODE.**
`checked_render` has no production caller.
Only two rustdoc examples (`render.rs:39`, `render.rs:45`)
and one test (`render.rs:251`).

**Side B, what actually runs.**
Shipped bodies are forbidden from carrying any fence token.
The test is `shipped_bodies_interpolate_nothing`
(`crates/hylla-workflow/src/defaults.rs:246`).
The fence is appended afterwards, by `fence_untrusted`
(`crates/hylla-harness/src/workflow.rs:530`).
The live render is `Template::render` (`crates/hylla-llm/src/prompts/mod.rs:341`),
which calls `render_body` and checks nothing.

So a user-declared body is delivered as written and never checked.

**The fork:** adopt Side A and wire `checked_render` into the live path,
or ratify Side B as the real contract and correct HYLLA §1.
Doing G6 either way requires this answer first.

### Ruling 2 — what scope does a corpus-wide verdict agent get?

This blocks G3.

Every spawn mints lagom authority from a `SpawnScope` built at
`crates/hylla-harness/src/workflow.rs:331`, carrying workflow, artifact,
branch and snapshot.
Admission needs a capability token bound to artifact, branch and snapshot.

`hylla_link_corpus` works across the whole corpus, possibly across artifacts.
It takes no artifact, no branch, no snapshot, no capability.

No document says which scope the verdict agent should be pinned to.
Candidates named by the blocked unit: a new corpus-wide scope,
a declared artifact scope, or a tool-less route.

**This got harder, not easier, in `38317a27`.**
`AgentSpawnRequest.authority` used to be an `Option`, refused at runtime.
It is now mandatory by type (`crates/hylla-workflow/src/engine.rs:368`),
with a `compile_fail` doctest proving a `None` cannot be written.
`spawn_one` (`crates/hylla-harness/src/workflow.rs:303`) no longer refuses —
there is nothing left to refuse.
So a corpus-wide agent must be handed a real `workflow_id` and `artifact_id`,
and `hylla_link_corpus` has neither. The ruling is now the only way through.

The second seam still stands: a workflow run cannot take a per-call input
(`RunSpec`, `crates/hylla-workflow/src/engine.rs:533`),
so the concept pair cannot reach the root step's fenced inputs.

---

## What the audit got wrong

It holds up. Six corrections, none of them load-bearing.

1. **Unit versus container mislabel.**
   It listed `impl_item`, `foreign_mod_item` and `internal_module` as *units*.
   They were already declared *containers* at the time it ran.
   The claim that neither has a body is still true.

2. **"No markdown kind" is too strong.**
   Markdown has a declared language rule in `unit_kind_rules.json`,
   with an empty unit list and a stated reason.
   What is missing is a markdown *prompt* kind in the taxonomy.

3. **"No ebook form at all" understates it.**
   EPUB does ingest, and lands on the paper prompts.
   The book forms that do exist are unreachable — nothing mints a `book.*` kind.

4. **`&'static str` bodies.**
   True when written. The field is now `Cow<'static, str>`.

5. **Line drift.**
   `lookup` moved 400 → 408.
   `enrichment_context` moved 366 → 411.
   `MissingTemplate` moved 62 → 63.
   The `render.rs` tests at 277 and 291 are now one test at 251.
   Re-derive before citing.

6. **One stale sub-claim.**
   "`hylla-mcp` admin prompts have zero tool-level tests" is no longer true.
   The file still has no in-crate tests; the stdio test now covers it.

---

## Queue order

Ask him the two rulings first. They unblock G6 and G3.

Then, in dependency order:

- G1 — the seed, and deleting the compiled registry. Everything else stands on it.
- G5 — the profile at ingest. Small, and G2 needs it to pick a group.
- G2 — the template to the enrichment agent.
- G7, G8 — the missing forms. Both need G1.
- G4 — the concept templates.
- G3 — after Ruling 2 and its runtime seams.
- G9 callee half — after the `calls` edge ships.
- G11 — last, at G12.

G10 is done.
