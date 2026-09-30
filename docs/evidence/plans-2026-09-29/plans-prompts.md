# Prompt template system audit at HEAD `84118bad9` (read-only)

**How this was checked.** I read the code, the decisions log (DL entries) and the board cards. I ran no builds or tests, because the task said read-only. MEASURED means I read it in the files. INFERRED means it is my reasoning about what happens at runtime.

**Verdict.** The low-level store is mostly right: no generic fallback, no borrowing another profile's body, required ingest arguments, a gate that checks only the kinds this ingest produces, and type checks. What sits on top of it is not right:
- Profiles do nothing: nothing reads them, and ingest resolves the name it is given as a component.
- A prompt body cannot tell one language from another.
- The shipped bodies do not show the fence.
- Shipped prompts are copied into settings rows once, so later changes to them never reach an existing install.
- The node-type taxonomy still reads a TOML file.
- Artifact types declare no splitter.
- Artifact type and prompt set are not recorded or filterable in the corpus.
- Prompts, workflow parts and host settings each handle shipped defaults a different way.

## Conformance table

| Rule | Status | Evidence |
|---|---|---|
| A missing (group, node type, action) body fails loud; no generic body | HOLDS (M) | `hylla-settings/src/prompt.rs:144-172`; `hylla-prompt/src/lib.rs:720-762`; tests `prompt.rs:566-589` |
| A profile never falls back to another's body (DL-253) | HOLDS (M) | `hylla-prompt/src/lib.rs:804-810`; `prompt.rs:523-536` |
| Coverage is judged over user-declared kinds (DL-195) | HOLDS for coverage (M) | `hylla-config/src/prompts.rs:75-161`, stored rows in `node_type.rs:56-140`. The kinds are raw grammar names, which breaks DL-298 (`builder/code.rs:757-759`) |
| Untrusted content is fenced; rendering fails loud without the fence | PARTIAL (M) | A body with a content slot is refused at write (`prompt.rs:68-89`) and at render (`render.rs:99-141`). A body with no slot gets a fence Hylla adds itself (`render.rs:41-47`). The analogy judge renders without any check (`hylla-concept/src/analogy/verdict.rs:185-191` → `fence.rs:91-93`) |
| Every ingest names an artifact type and a prompt set | HOLDS (M) | CLI `cmd/ingest.rs:285-293`, MCP `tools/ingest.rs:871-877`, app `dto.rs:697-701` |
| Ingest finds its kinds and checks only those, before any write (DL-378 items 4, 7, 8) | HOLDS (M code; tests named, not run) | `hylla-prompt/src/lib.rs:580-644`; `hylla-cli/tests/ingest_gate_three_hosts.rs` |
| Type registry is open; an undeclared type is refused; a set on the wrong type is refused (DL-383 item 3) | HOLDS (M) | `lib.rs:903-925`; `artifact_type.rs:336-412` |
| Per-type prompt set is shown pre-filled, never used silently | HOLDS (M) | `artifact_type.rs:414-497`; `IngestLauncher.tsx:127,295` |
| The prompt set is recorded per artifact@branch | HOLDS (M) | `artifact_profile.rs:1-70`; `cmd/ingest.rs:582-589` |
| DL-297 keystone: `Template.body` holds declared text | HOLDS (M) | `hylla-llm/src/prompts/mod.rs:45-59` (a `Cow`, filled from settings.db) |
| A profile is an ordered list of components, used at ingest (DL-378 item 3) | VIOLATED (M) | See D1 |
| Bodies are specific to language and block type (DL-378 item 5) | VIOLATED (M) | See D2 |
| Overlapping bodies refused when a profile is created (DL-383 item 2) | VIOLATED on main; lane has an incomplete fix (M) | See D11 |
| The fence is visible in the template (DL-253 rulings 3–4, DL-272) | VIOLATED (M) | See D3, D4 |
| Settings live only in settings.db; no TOML; defaults are definitions and a user's change is a row (DL-361, 363, 390) | VIOLATED (M) | See D5, D7 |
| Components all follow one model | VIOLATED (M) | See D6 |
| An artifact type declares its splitter and size (DL-395 item 3) | VIOLATED (M) | See D8 |
| Artifact type and prompt set are first-class corpus columns you can filter on (DL-297 items 6–7) | VIOLATED (M) | See D9 |
| The app and MCP have the same power (DL-297 item 5, DL-360 item 2, DL-378 item 9) | VIOLATED (M) | See D10, D12 |
| Every shipped body is reachable (DL-297 falsifier) | VIOLATED (M) | See D16 |
| DL-402 scope: prompts and taxonomy are declared | HOLDS (M) | — |
| Fence bypass for embedder input only (DL-299) | UNTESTED | — |
| Concept mapping gets the same prompt-set treatment (DL-297 item 4) | UNTESTED | Concept tools take an explicit key and read settings rows only (`concepts.rs:1087-1110`) |

## Defects, with repros

**D1. Profiles are dead; the "prompt set" is really a component** (MEASURED)
- Ingest resolves the name through `group_get` (the component table) and the shipped components only. It never reads `prompt_profiles` (`hylla-prompt/src/lib.rs:680-698, 917`).
- Nothing outside hylla-settings calls a profile function, except one test (`hylla-workflow/tests/shipped_defaults.rs:248`).
- The code says so itself: "nothing here reads the list for bodies" (`prompt_profile.rs:10-12`).
- Served types key on `prompt_group` only (`artifact_type.rs:336-355`), so a profile cannot declare which types it serves.
- Repro:
  1. Create component `rust` with a body at `code.function/summarize`.
  2. `profile_create("my-repo", …, ["rust"])`.
  3. `hylla ingest <repo> --type code --prompt-profile my-repo` fails with `prompt profile "my-repo" is not declared` (`MissingGroup`).

**D2. No coordinate can carry a language** (MEASURED)
- A node's kind is `code.<grammar kind>`, with no language in it (`builder/code.rs:757-759`).
- The taxonomy keys on that raw kind alone (`prompts.rs:510-552`).
- `function_definition` is a unit for bash, C, C++ and Python alike (`seed/unit_kind_rules.json`).
- Repro: `hylla_admin_node_type_upsert raw=code.function_definition key=code.python_function` also moves the C, C++ and bash functions to that key. No declaration can separate them.

**D3. The shipped bodies carry no visible fence** (MEASURED)
- Of the 43 shipped enrichment bodies, 0 contain `⟪HYLLA_DATA⟫` or `⟦HYLLA_CONTENT⟧`. Only `concept/analogy_judge` carries the fence (`hylla-workflow/definitions/prompts/enrichment.json`, `rendered.json`).
- `render_node_prompt` adds a fence Hylla writes itself (`render.rs:45`).
- Two docstrings claim the opposite: `render.rs:10-13` and `fence.rs:86-89` say production never adds markers a body does not carry.
- Repro: `hylla_admin_prompt_get {prompt_group:"default", node_type:"code.function", action:"summarize"}` returns a body with no fence.

**D4. A body with no content slot silently drops the concept data on the judge path** (MEASURED path; outcome INFERRED)
- The write check `check_body` accepts a body with no slot (`render.rs:66-68`).
- The judge renders through `Template::render` → `render_body`, which does a plain `replace` (`verdict.rs:190`, `fence.rs:91-93`). With no slot to replace, the concept content never reaches the model.
- Repro: `hylla_admin_prompt_upsert {prompt_group:"default", node_type:"concept", action:"analogy_judge", template:"Judge the two concepts; reply JSON."}` is accepted. Every later verdict is then made with no concept cards.

**D5. Shipped prompts are copied into settings rows once and never updated** (MEASURED; card `d0926-stop-seeding-prompts`)
- These all seed on start:
  - serve: `cmd/serve.rs:351`
  - app: `app/src-tauri/src/hylla.rs:783`
  - devserver: `devserver.rs:611`
  - `workflow run`: `cmd/workflow.rs:213`
- The seed writes each key once and never again (`ON CONFLICT DO NOTHING` plus a seed record, `prompt_seed.rs:194-203`).
- Prompts are absent from shipped-review and Reset (`shipped_review.rs:40-43`).
- Result: a release that changes a shipped body never reaches an install whose copy the user never edited. There is no "default / changed" label and no Reset for prompts.
- Read paths look only at rows and ignore the shipped layer that ingest uses: `admin_prompts.rs:236`, `concepts.rs:1104`, and the workflow step lookup. They will disagree with ingest once seeding stops.

**D6. Three different models for shipped defaults** (MEASURED)
- Workflow composites and artifact types follow the Debian conffile rule: an unedited row follows the release, an edit is kept with a warning, and Reset exists (`defaults.rs:358-418`, `artifact_type.rs:532-581`).
- Prompts are copied once (D5).
- Host components are sparse rows over a shipped definition, with nothing copied on read (`hylla-config/src/components.rs:1-10`).
- DL-378 item 1 says prompt components take "the same shape as workflow composites". Today they do not.

**D7. The prompt taxonomy reads a TOML file** (MEASURED; cards BIG-7 30edf845 and 8cb5d681)
- The CLI still has a global `--config` flag, described as "Path to a `hylla.toml`" (`cmd/mod.rs:53-56`).
- That path reaches the taxonomy at `cmd/ingest.rs:629`, `hylla-mcp/src/lib.rs:986` and `hylla-config/src/prompts.rs:335-347` (`Layer::from_file`, plus an environment layer).
- The app passes `None` (`hylla.rs:588-591`). So one corpus can get different taxonomies from the CLI and from the app.
- The shipped taxonomy is itself written as a TOML constant (`prompts.rs:75`).

**D8. Artifact types have no splitter or size** (MEASURED)
- The columns are only name, description and covers (`artifact_type.rs:28-41`, `seed/artifact_types.json`).
- DL-395's falsifier is met as it stands: "an artifact type with no declared splitter".

**D9. Artifact type and prompt set are not facets of the corpus** (MEASURED)
- The prompt set is a key/value row in settings.db (`artifact_profile.rs:8-10`).
- The artifact type is not recorded anywhere after ingest (`cmd/ingest.rs:570-589`).
- The storage crates never mention either.
- `SearchRequest` has no filter for either (`hylla-fe-api/src/dto.rs:460-491`).

**D10. No MCP or app surface for profiles** (MEASURED)
- `registry.rs:307-445` lists prompt, node-type, group, artifact-type and served-types tools. None of them is for profiles.

**D11. Overlap refusal (DL-383 item 2)**
- Main has no check (`prompt_profile.rs:145-185`).
- Lane `wt-mvp-ingest` has an uncommitted `body_overlaps` check for profile create, profile update and seeding. It has three gaps:
  - It reads rows only, so it misses shipped bodies once seeding stops.
  - `prompt_upsert` (`prompt.rs:102-135`) can add a clashing body to a component that a profile already names, with nothing to stop it.
  - It guards profiles that nothing reads (D1).

**D12. The app cannot edit artifact types, served types or the node-type taxonomy** (MEASURED)
- `app/src-tauri` exposes only group, prompt and per-type-default commands (`settings_groups.rs`, `hylla.rs:282-296`). MCP can do all three.

**D13. Omitting the group silently writes to `default`** (MEASURED)
- `admin_prompts.rs:76-81` and `router.rs:1299,1322,1346` treat a missing group as `default`. The MCP tool echoes the group back; I could not tell whether the devserver routes do.

**D14. A body can be written under a component that does not exist** (MEASURED)
- There is no group check at `prompt.rs:102-135`, and no foreign key (noted at `hylla-mcp/src/lib.rs:1710-1712`). The result is a component with no row and no description.

**D15. Creating a group with an existing name replaces its description instead of refusing** (MEASURED)
- `prompt_group.rs:159-184`. DL-383 item 2 says names are unique, checked at creation.

**D16. The `book.*` bodies can never be used** (MEASURED)
- The taxonomy maps no kind to `book.*` (no matches in `prompts.rs`).
- EPUB files go through the document loader, which mints `doc.*` kinds (`docload.rs:1-46`), and those map to `paper.*` bodies.
- So an `ebook` ingest is summarized with paper prompts (INFERRED), and the five shipped `book.*` bodies are dead.

**D17. Enrichment context with no pinned prompt set returns `prompt: null`** (MEASURED; `enrich.rs:893-896`, test at `:2551-2572`)
- The workflow fan-out refuses such an item (`node_dispatch.rs:214-223`).
- An outside harness calling the MCP tool directly can still summarize with no template.

## Proposed fix order (lanes)

1. **Finish c0c6a7f8 in `wt-mvp-ingest`, then widen it.**
   - Check overlaps over rows plus the shipped layer.
   - Also refuse a `prompt_upsert` that creates an overlap in an existing profile.
   - Accept when: a test that adds a clashing body after the profile exists is refused and names both components; removing the clash lets the same write through.
2. **Prompt defaults become definitions** (card `stop-seeding-prompts`, BIG-7 U3b; needs Q6).
   - Accept when: after serve or app start on a fresh data dir, `prompt_templates` has 0 rows; a changed shipped body reaches an unedited install; an edited row shows "changed" with Reset on MCP and in the app; admin get/list, concept and workflow lookups read the same layered view as ingest.
3. **Make profiles real** (needs Q1).
   - Ingest takes a profile name or an inline list of components; the profile declares which types it serves; add MCP and app create/read/update/delete for profiles.
   - Accept when: the D1 repro ingests; the per-node body comes from the component the profile names; the overlap refusal comes from lane 1.
4. **Make the fence visible and enforced** (needs Q3).
   - Rewrite the 42 shipped bodies with a visible fence; refuse a chat body with no slot at write and at render; send the judge through `checked_render`; fix the false docstrings.
   - Accept when: every shipped body passes `checked_render` with the slot; the D4 repro is refused at write.
5. **Add a language axis to the taxonomy** (needs Q2).
   - Accept when: the D2 repro can split Python from C by declaration alone; the shipped default maps both to the same body.
6. **Take the taxonomy off TOML.**
   - Ship it as a JSON definition; remove the file and env layers from prompts; retire `--config` for prompts.
   - Accept when: a `hylla.toml` `prompts.node_types` has no effect, or is refused; the CLI and app resolve the same taxonomy.
7. **Artifact type declares its splitter and size** (DL-395 item 3).
   - Accept when: a mismatch between type, prompt set and splitter is refused before any write, on all three hosts.
8. **First-class facets** (needs Q5).
   - Record artifact type and prompt set as corpus artifact columns in the publication write; add search and query filters on MCP and the app.
   - Accept when: filtered search returns only matching artifacts, confirmed by reading rows.
9. **App parity.** Add editors for artifact types, served types, node types and profiles. They need a real app run with screenshots read (Rule Zero).
10. **Books.** Map `book.*` kinds from an EPUB structure builder (DL-378 item 6), or stop `ebook` from being served with paper bodies.
11. **Small fixes:** no default group in the admin tools and routes; group create refuses an existing name; upsert refuses a component that does not exist.

## UNCERTAIN - FOR THE DEVELOPER

**Q1. Is the "prompt set" an ingest names a profile or a component?**
- What happened: DL-378 made a profile an ordered list of components. The code built profiles, but ingest resolves the name as a single component, and nothing reads profiles (D1).
- Why it matters: until this is settled, the overlap check guards nothing, and "math-books = math + book" cannot be used.
- Options:
  - (a) The prompt set is a profile; add inline composition; the profile declares which types it serves.
  - (b) Drop profiles; a component is the prompt set. This reverses DL-378 item 3.
  - (c) Accept either by name. This needs names to be unique across both tables; `default` is both today.
- My recommendation: (a), with one namespace for component and profile names.

**Q2. How should prompts become specific to a language?**
- What happened: DL-378 item 5 wants a Rust function and a Python function to get different bodies. Kinds carry no language, and `function_definition` covers four languages (D2).
- Options:
  - (a) Key the taxonomy on (language, raw kind). The shipped default maps every language to the same keys; users split them by declaration.
  - (b) Add language as a fourth part of the coordinate.
  - (c) Amend DL-378 item 5 to language-neutral bodies.
- My recommendation: (a). It adds no fallback, keeps coverage checkable, and changes only the declaration.

**Q3. May a body have no content slot and rely on a fence Hylla adds?**
- What happened: 42 of the 43 shipped bodies have no visible fence; Hylla wraps one around the data at render time (D3). DL-253 rulings 3–4 put the fence in the template where editors see it, and DL-272 forbids adding markers on the user's behalf.
- Options:
  - (a) Every chat body carries a visible fence; a slotless chat body is refused.
  - (b) Rule that a slotless "directive" body is allowed with a fence Hylla adds. This amends DL-253 ruling 3, and the docstrings would need fixing.
- My recommendation: (a). It is what you ruled, and D4 shows the slotless shape already loses data silently.

**Q4. Is DL-298 (ingest mints semantic kinds) still wanted?**
- What happened: production mints raw grammar kinds, and a declared taxonomy maps them to keys instead (DL-195). Nothing supersedes DL-298.
- Options:
  - (a) Record that the declared taxonomy supersedes DL-298.
  - (b) Canonicalise kinds at the builder as DL-298 says.
- My recommendation: (a), together with Q2(a). It is built, it is declared, and it keeps language information available.

**Q5. Do artifact type and prompt set still belong in corpus artifact metadata as filterable columns (DL-297 items 6–7)?**
- What happened: neither is in the corpus. The prompt set is a settings.db key/value row, and the type is not recorded at all (D9).
- Options:
  - (a) Real columns in the corpus artifact table, written in the publication write, with search filters.
  - (b) Keep them in settings.db and filter by joining across databases.
  - (c) Drop the requirement.
- My recommendation: (a). DL-297 says "first-class column", and filters belong where the rows are.

**Q6. Which model for shipped defaults should apply to every kind of component?**
- What happened: prompts are copied once, composites and types follow the conffile rule, and host components are sparse rows (D5, D6). DL-390 bans "a default copied into a row on read". The conffile seeds write at startup, not on read.
- Options:
  - (a) Shipped definitions sit beneath the rows, and only edits are rows, for everything. This is DL-390 item 2 literally, and composites and types migrate too.
  - (b) The conffile rule for everything, prompts included.
- My recommendation: (a) for prompts now, since it is already half-built as the shipped layer. Composites and types move under the same no-TOML work.

**Q7. Should the shipped prompts be modular components?**
- What happened: a single `default` component holds all 43 bodies for code, Markdown, papers, books and concepts. DL-378 item 2 names `markdown`, `rust` and `book` as example components.
- Options:
  - (a) Ship one component per format or language, plus a `default` profile that composes them.
  - (b) Keep one big component.
- My recommendation: (a). A user can then build "rust + markdown" from shipped parts, and it makes Q1(a) useful from the first day.