# Ingest fixes plan — speed, Rust readiness, unparsable files, monorepo, settings

One recommendation per problem.
Built from four research reports and one debate that attacked them.
Rulings it serves: DL-494, DL-495, DL-345..DL-351, DL-386, DL-486, DL-490, HYLLA §1.

How to read it:
- **Measured** = someone ran it. **Code** = read in the source, not run. **Inferred** = not proven.
- Line numbers are hints. Re-derive them before editing.
- Evidence files: `hylla-evidence-ingest-research/` under the declared build scratch root.

---

## Decisions you owe first

Each one blocks a lane. My recommendation is in **bold**.

1. **What does the 2 s / 10 s target (DL-494 item 2) cover?**
   - Problem: a cold rust-analyzer needs 16–35 s before its first answer on Hylla (measured).
   - So the target cannot include language-server edges on a cold server.
   - Option a: the target covers nodes only. Edges get their own timed target.
   - Option b: the target covers nodes and edges. Then a warm server must be kept running.
   - **Recommend a.** The version still becomes queryable only when nodes AND edges are written
     (one go/no-go, DL-490 item 1). Edges get a target once the cheap fixes are measured.

2. **How many rows should a Hylla ingest store?**
   - Problem: apply alone takes ~7.9 s for 1.04M rows at the best rate measured (132k rows/s).
     Parse adds ~4.9 s. That is over 10 s before any language-server work.
   - Rows today (run without the minified JSON file): 1.04M.
     - 488k slot anchors (two per declaration).
     - Hundreds of thousands of statement nodes (803k in the first run).
     - JSON data split into one node per key (233k `code.pair` in the first run).
   - **Recommend:** keep slot anchors as a field on the declaration row, not as separate rows.
     That keeps rename-stable ids (DL-217) and removes ~47% of rows.
     It touches identity, so it is your ruling.
   - **Recommend:** a JSON data file splits only to its top-level keys, by a declared rule.

3. **May a declared default rule send `LICENSE`, `NOTICE` and `.txt` to the plain-text route?**
   - Today every fixture refuses on `LICENSE`.
   - DL-386 left "saved opt-in per file pattern" open.
   - **Recommend yes:** a shipped, editable rule, labelled `plain-text` on every node, as DL-386
     already requires.

4. **What happens to binary files (`.icns`, `.db`)?**
   - DL-383 item 3: never "ingest what fits", never skip silently.
   - **Recommend:** a declared route that makes one `binary` node (hash, size, no content).

5. **Tree-sitter parse errors inside a valid file: warn or refuse?**
   - Today nothing checks them. A grammar gap could ingest wrong shapes silently (code).
   - **Recommend warn and label the node.** Refusing breaks "every valid repo" (DL-495 item 1).
   - DL-433 item 2 still refuses an ingest when any source file has a SYNTAX error the language
     server reports. Warn-and-label fits a tree-sitter error in a file the server accepts; a
     wider answer changes DL-433 and must name it.

6. **May Hylla rebuild in-repo package links (`node_modules/<name>`) in the server's copy?**
   - Without them, cross-package TS and JS edges never appear (measured).
   - **Recommend yes, as a declared rule** read from the workspace file. Never a pnpm clone.

---

## The neutral name: **part**

- A **part** is one directory that its language's own build tool treats as a root:
  a Cargo workspace, a Go module, a JS/TS package with its `tsconfig`, a Python project.
- Why "part": short and plain, and no language or tool already uses it.
- Rejected: package, module, workspace, project, unit, component (each already means something
  else in some language, or in Hylla itself).
- Packages inside a part keep their language's own name (`crate`, `package`).

---

## 1. Speed

### What is wrong today (measured)

- A structural ingest of Hylla took **1,980 s** (2,068 files).
- It used ~1.2 of 12 cores.
- One minified 5.6 MB JSON file cost **~1,100 s** of that.
  - Cause: `byte_col` (`crates/hylla-ingest/src/parser.rs:850`) scans back to the last newline on
    every call. A one-line file has no newline, so each call scans to byte 0.
  - Same data on 214k lines: 0.78 s instead of 547 s.
- Without that file it still took **442 s**:
  - language-server passes 272 s,
  - apply 142 s,
  - parse 17.6 s, walk 6 s.
- Other causes:
  - Apply prepares 3–4 SQL statements per row. `prepare_cached` is used nowhere in
    `crates/hylla-storage-sqlite/src/apply.rs` (checked).
    Replay bench: 30k rows/s today, 83k cached, 132k with per-row probes skipped.
  - Each code file is parsed **five times**, and tree-sitter queries are compiled per file.
    A parallel single pass over Hylla took 4.87 s.
  - The server client closes and re-opens the whole file before **every** query
    (bage `lsp.rs` `did_open`). 5–14× slower on big files (measured).
  - bage `position_at` scans from byte 0 on every call. Same class of bug as `byte_col` (code).
  - Each server gets one request at a time. Five passes run one after another (code).
  - JS, TS and TSX each start their own `tsc` (code).

### Recommended fix (simplest first)

1. **Positions come from tree-sitter, not text scans.**
   - bage emits each block's row and column (`Point`). Delete `byte_col`.
   - For gaps between blocks, and for `position_at`, build one line table per file and
     binary-search it.
2. **Parse each file once.**
   - The type gate, build and linkage all use the same tree.
   - Compile each language's queries once (in bage).
   - Run parsing on a bounded CPU pool (`tokio::task::spawn_blocking`).
     `rayon` is only in `Cargo.lock` as a transitive dep; a direct one needs your approval
     (DL-382), and is not needed.
3. **Apply with cached statements.**
   - `prepare_cached` everywhere, with the cache sized to the number of distinct statements.
   - One guarded check "this artifact and branch has no open rows". If true, skip per-row probes.
   - Write in batches (DL-486 item 1). The version stays hidden until its structure is fully
     written (DL-490 item 1).
4. **Cheap language-server fixes before any rewrite.**
   - Open each document once per session.
   - One sweep instead of five passes.
   - One `tsc` for JS, TS and TSX.
   - Then re-measure. Only if needed: several requests in flight per server (a bage client change).
5. **Measure rust-analyzer's cold start in three ways** before changing it:
   as today; with `cargo.targetDir` on a persistent per-artifact scratch dir; with the warm pool.
   Do not switch off build scripts or proc-macros: macro-made items would lose edges.
6. **Fewer rows**, once you rule on decision 2.

Rejected: dropping the readiness probe for rust-analyzer's `quiescent` signal.
The signal is already used first. It said "ready" while answers were empty for 28 s (measured).

### What it costs

- Two bage releases plus pin bumps (DL-386 item 6).
- Storage change is local to `apply.rs`.
- Row reduction touches readers in `hylla-enrich`, `hylla-search`, fe-api and MCP.

### How we prove it

- Failing tests first:
  - a one-line 5 MB JSON fixture parses in under 1 s (today ~547 s);
  - a test counting parses per file asserts exactly one;
  - a test asserting one `didOpen` per document per session.
- Timed targets, release build, this machine, fresh data dir, before and after:
  - Hylla nodes stage: ≤10 s, aiming at 2 s (DL-494 item 2);
  - apply ≥80k rows/s, re-measured at 1M rows (the full-text cost is only measured at 49k);
  - language-server stage: a number recorded per fix, target set after step 4.
- Run on the fixtures first. Hylla itself only as a scratch measurement (DL-494 item 1).

### Lanes (one seam each)

- **bage-positions** (bage): `Point` on blocks, name byte range, line table for `position_at`,
  query cache.
- **bage-lsp-open-once** (bage): open each document once.
- **ingest-parse-once**: one parse per file on a CPU pool; type gate on the parsed results;
  delete `byte_col`.
- **storage-apply-cached**: cached statements and the guarded first-ingest path.
- **ingest-lsp-one-sweep**: one sweep, one `tsc`. After both bage lanes.
- **ingest-row-count**: after your ruling on decision 2.

---

## 2. Rust readiness (the `use std::fmt::Write as _;` hang)

### What is wrong today

- Valid, idiomatic Rust hangs the ingest. This is our bug, not bad code.
- Cause chain (measured and code):
  1. The readiness probe is the first imported name in the first file per language
     (`first_import_uses`, `crates/hylla-ingest/src/lsp/symbols.rs:146`).
  2. bage records `as _` as an import named `_`.
  3. The lifetime `'_` contains an identifier `_`, so it matches. It becomes the probe
     (`crates/hylla-agent-skill/src/lib.rs:76:55`).
  4. rust-analyzer can never resolve `'_`. It still answered `[]` after 45 s (measured).
  5. The wait is 120 s, then a refusal. All five passes use the same probe.
- Go has the same bug: `import _ "embed"` and `_ = x` (gopls still `null` at 25 s, measured).
- A quieter bug: if a file has no usable import, the probe falls back to an in-file name.
  That answers early, so empty call lists are read as "calls nothing" (code).
- `name_offset` finds a name by searching text (`symbols.rs:302`). Likely wrong for a Python
  decorator holding the name, a Go receiver with the same name, or doc comments (inferred).

### Recommended fix (all in bage, which we own, DL-307)

1. **Facts:** `_` never becomes an import name. Identifiers inside a lifetime or a label are not
   name uses. Go `_` is not a name use.
2. **Names by position:** bage blocks carry the name node's byte range from tree-sitter's `name`
   field. Delete `name_offset`.
3. **A sturdier readiness rule:**
   - wait for the declared signal first (as today);
   - then probe candidates, those that resolve inside the artifact first;
   - accept only an answer that points at a **different file**;
   - cap the attempts; on refusal, name every candidate and its last answer;
   - one probe per part (see Monorepo).
4. **Pin the gopls signal with a test.** It only fires because bage does not claim
   `workDoneProgress`.
5. **Warnings for valid but weaker code** (DL-495 item 1): a declared, editable rule set.
   Each rule: id, language, tree-sitter query, why the graph is weaker, a reference link.
   Shipped rules: Rust `use x::*`, Go `import . "p"`, Python `from x import *`, dynamic imports,
   macro-made items, `export * from` barrels.
   Results go in the ingest report and the MCP ingest response.

### What it costs

- One bage release for 1–4. Hylla deletes `name_offset` and adapts to the new API.
- The warning rules are a new settings row kind plus one pass over existing trees.

### How we prove it

- Failing tests first:
  - bage: the header of `crates/hylla-agent-skill/src/lib.rs` verbatim yields no `_` import;
  - bage: a Go file with `import _ "embed"` and `_ = x` yields no `_` name;
  - a readiness test where the only in-file answer exists: must not count as ready.
- A Rust fixture holding every valid pattern from the research (DL-495 item 1):
  `as _`, `extern crate x as _`, lifetime equal to an import, `r#type`, non-ASCII names,
  `#[path]`, `#[cfg]` twins. Go, Python and TS fixtures get their own lists.
- Timed: the fixture ingests with no readiness wait beyond the server's own ready time plus 1 s.
  The rust fixture today: 2.98 s total, 2.9 s of it rust-analyzer.

### Lanes

- **bage-facts-names** (bage): steps 1 and 2.
- **bage-ready-rule** (bage): step 3 as a bage API, and step 4.
- **fixtures-valid-patterns** (fixture repos): kept red until the bage lanes land.
- **ingest-pattern-warnings**: step 5.

---

## 3. Unparsable files

### What is wrong today

- Every fixture refuses on `LICENSE`. Two also refuse on `go.mod` (measured).
- In Hylla, 208 of 2,489 routed files would refuse (measured by a replica of the router):
  data (`.stdout`, `.txt`, `.tsv`), XML under other names (`.svg`, `.plist`, `.storyboard`),
  binaries, shell scripts, `LICENSE`, `go.mod`, `flake.lock`.
- One is genuinely wrong code: a stray tracked `app/src-tauri/src/modules/remote/pairing.rs.impl-scratch`.
- Refusals arrive one class at a time, after a full walk that already parses every file (code).
- The refusal says "declare `plain_text`", but no CLI, MCP or app surface seems to set it (code).
  This is an absence claim: a second agent must try to refute it first (HYLLA §12).
- The file-name → route map is compiled into bage. That breaks HARDCODES-NOTHING.

### Recommended fix

1. **Classify every file before parsing anything.** Return ONE refusal listing every file,
   grouped by reason, with the fix for each group.
2. **Move the route map into declared settings rows** (DL-386 item 4), shipped as editable
   defaults:
   - `.svg`, `.plist`, `.storyboard`, `.xcscheme`, `.entitlements` → XML;
   - `.jsonc` → JSON;
   - `go.mod`, `go.work`, `requirements.txt` → dependency data;
   - `uv.lock`, `Pipfile.lock`, `flake.lock`, `bun.lock`, `Gemfile.lock` → lock files,
     read-only (DL-494 item 3);
   - `LICENSE`, `NOTICE`, `.txt` → plain text (decision 3);
   - binaries → decision 4.
3. **Make the plain-text flag reachable** from CLI, MCP and the app, or fix the message.
   Only after the absence is confirmed.
4. **Count tree-sitter `ERROR` and `MISSING` nodes per file.** Warn and label (decision 5).
5. **Fix the wrong code in its own branch** inside the lane (DL-495 item 2):
   delete or rename the `.impl-scratch` file.

### What it costs

- A new route-rule row kind, read in the walk. bage keeps a parser per language but stops
  owning the file-name map.
- `go.mod` support in the existing Go dependency parser. No new dependency.

### How we prove it

- Failing tests first:
  - a repo with three kinds of bad file gets ONE refusal naming all three;
  - no parse happens before that refusal (counted);
  - each fixture with `LICENSE` and `go.mod` ingests;
  - a file with a deliberate syntax error ingests with a warning and a label.
- Timed: the full refusal on a Hylla-sized tree in under 1 s (today: after a 736 s walk).

### Lanes

- **ingest-classify-first**: steps 1 and 4.
- **settings-route-rules**: step 2 (moves the map out of bage).
- **cli-plain-text-flag**: step 3, after a second agent checks the absence.
- **repo-stray-file**: step 5, a one-file change.

---

## 4. Monorepo (one artifact, every part)

### What is wrong today

- rust-analyzer never loads `app/src-tauri` and `mobile/src-tauri`.
  - Hylla's root `Cargo.toml:5` excludes them. rust-analyzer looks only up, then one level down.
  - The server said `quiescent:true, health:ok` and answered `[]` for 28 s on such a part
    (measured on a probe repo).
  - Our marker check still reports those files as served (code).
- One session per language, one root folder, one probe per language (code).
- Every unit in an unloaded part gets an empty answer, dropped with no error.
  That is a silent loss (code).
- Calls from TSX into TS, or TS into JS, are recorded as external (code, not run).
- Targets outside the repo are stored as absolute machine paths (measured).
  rust-analyzer even picked Homebrew's Rust, not rustup's.
- The server's copy has no `node_modules` or venv, so cross-package TS and Python edges vanish
  (measured on probe repos).
- No fixture has a nested workspace, `go.work`, a pnpm workspace or two Python projects.

What already works (measured): one server can serve every part when told about them.
- rust-analyzer: `linkedProjects` → answer in 3.7 s.
- gopls: two modules with no `go.work` resolve with no config.
- pyright: per-part `extraPaths` → answer in 0.4 s.
- tsc: answers once package links exist.

### Recommended fix

1. **Find parts by declared rules, before any write.** Each server row declares its part markers.
   Every code file maps to exactly one part. Files with no part: ONE refusal listing them all.
   This replaces the marker check.
2. **One server process per artifact, branch and server program**, told about every part.
   - A declared `initialization_options` template with a `{{part_manifests}}` placeholder
     (rust-analyzer `linkedProjects`).
   - Python through `workspace/configuration` (test it first; a config file in the copy is the
     measured fallback).
   - One process per part stays a declared option, for memory.
3. **One readiness probe per part.** A part whose probe stays empty refuses loudly.
4. **Every answer becomes a path id stored on the node** (DL-495 item 3):
   - inside the artifact: artifact-relative path (DL-348 item 4);
   - outside: origin rules declared per server, filled by declared commands
     (`rustc --print sysroot`, `go env GOROOT GOMODCACHE`); never compiled path patterns;
   - anything unmatched: counted and reported, never silent;
   - percent-decode first.
   - Before storing any of these: pin the server's toolchain, so ids match across machines.
5. **Join across all languages** in one parallel clean-up step, as imports already do.
6. **Package links in the copy** as a declared rule (decision 6).
7. **A monorepo fixture**, red until it passes: root Cargo workspace plus an excluded one two
   levels down; Go with and without `go.work`; a pnpm workspace with TS and TSX packages;
   two Python projects. Each part has one cross-part call that must become an edge.

### What it costs

- A new part-rule field per server row, and a template field.
- bage: pass `initializationOptions` and several `workspaceFolders`.
- Not yet measured: whether rust-analyzer shares crates between linked projects, and its load
  time with many. Measure before choosing one process as the default.

### How we prove it

- Failing tests first: the monorepo fixture; a test that an empty answer in an unloaded part
  refuses instead of dropping; a TSX → TS call becomes an edge; no stored id starts with `/`.
- Timed: parts parse in parallel. The monorepo fixture's node stage within 1.2× of its largest
  part alone.
- Hylla itself: `app/src-tauri` and `mobile/src-tauri` nodes and call edges present.

### Lanes

- **fixtures-monorepo** (fixture repo): kept red.
- **ingest-parts**: part rules and the one combined refusal.
- **bage-lsp-folders** (bage): init options and workspace folders.
- **ingest-lsp-per-part**: per-part probe and the cross-language join. After `ingest-lsp-one-sweep`.
- **ingest-external-ids**: path ids, origin rules, toolchain pin.

---

## 5. Settings (language-server time limits)

### What is wrong today

- Nobody can change `lsp.session_bounds` or `lsp.session_pool`.
  - The setters exist. Only tests call them (checked: the `hylla-mcp` call is in its test module).
  - CLI: `hylla settings set lsp.session_bounds …` → "is not a settings row", exit 1 (measured).
  - No MCP tool, no app route.
- The refusal tells the user to set that key. No surface can.
- A newer shipped default never reaches an existing install. `settings review` cannot show it.
- One 120 s ready wait for every language. tsc answers in 0.13 s; cold rust-analyzer needs 16–35 s.
- Some bage client fields are fixed in code (`diagnostic_failures`, `hover_content_format`,
  `stderr_tail_bytes`).
- The fe-api copies the MCP conversion code, so every new field lands twice.

### Recommended fix

1. **Register both rows in the existing component registry** (`hylla_config::COMPONENTS`).
   No new registry. The CLI already routes through it.
   - `set` merges the patch, validates the whole row, then writes. A partial or zero row is
     refused with nothing written.
   - `reset` writes the shipped value, never a delete.
   - Both rows join `settings review`.
2. **Fold the fe-api copy into one shared conversion** before adding fields.
3. **Per-server limits:** an optional overlay on each server row, applied at handshake.
   Ready wait matters most.
4. **Declare the remaining bage client fields** in the same row.
5. **MCP writes wait for the DL-483 approval flow.** That flow (scopes plus approval) is its own
   lane for every setting, not this one.

### What it costs

- Moves two structs from `hylla-settings` into `hylla-config`.
- Decide whether these rows take environment overrides like other components. Recommend no.

### How we prove it

- Failing tests first: the refused CLI call above returns `saved`; the next ingest reads the value;
  a partial row is refused with zero writes; `settings review` shows a newer shipped value;
  a tsc-only ingest with a 2 s per-server wait succeeds while rust-analyzer keeps its own.

### Lanes

- **settings-lsp-rows**: steps 1 and 2.
- **settings-lsp-per-server**: steps 3 and 4.
- **settings-scopes-approval** (DL-483): separate, every setting.

---

## Order

- At most two Rust lanes at once (DL-431). bage lanes count.
- Fixture lanes go first and stay red (DL-348 item 10).

1. fixtures-valid-patterns · fixtures-monorepo
2. bage-positions · bage-facts-names
3. bage-lsp-open-once · bage-ready-rule
4. ingest-parse-once · storage-apply-cached
5. ingest-classify-first · settings-lsp-rows
6. ingest-lsp-one-sweep · settings-route-rules
7. ingest-parts · bage-lsp-folders
8. ingest-lsp-per-part · ingest-external-ids
9. settings-lsp-per-server · ingest-pattern-warnings
10. After rulings: ingest-row-count · cli-plain-text-flag · repo-stray-file

Re-measure Hylla's timing after steps 4 and 6. Record before and after.

---

## Not proven yet

- Request pipelining at Hylla scale (one probe showed 1.8×).
- Whether rust-analyzer serves reads in parallel.
- Full-text index cost at 1M rows.
- Why `lsp.calls` took 131 s in one run and 180 s in another.
- rust-analyzer cost of build scripts in the throwaway copy.
- TSX → TS drop (code only). Python decorator and Go receiver name bugs (inferred).
- Suspected quadratic in bage `resolve_name`.
- Only the rust fixture was timed.
- The `plain_text` absence (needs a second agent).

## Tool refusals reported (DL-455)

- Context7 was not signed in for any agent (only `authenticate` offered). Docs came from
  official sites instead. §8 requires Context7: this needs fixing.
- The shell-write gate refused writes whose targets were outside the repo, when given as
  variables, relative paths after `cd`, `tee`, or `2>/dev/null` (four reports). Looks like a
  gate defect.
- The command-word gate refused read-only `git ls-files | rg …` and globbed `rg` lines.
  Looks like a gate defect.
- Correct refusals: `git archive` (subagents run read-only git), a `ps` form, `rg -rn`.
- One agent's command contained `sed`. It read nothing; the file was then read with Read.
