# IMPORT_RESOLVER_GAP — in-repo imports that fail to resolve, by CAUSE

Scope: the BUG half of the DL-261 split (`docs/MVP_DECISIONS_LOG.md:9714-9716`) — IN-REPO
unresolved imports that point at files the corpus already holds. External unresolved imports
(`react`, third-party crates) are out of scope and are correctly not edges.

Access date 2026-09-01. Read-only. No Rust changed, no git state touched, no cascade record written,
`node.py`/`check_nodes.py` not invoked.

---

## 0. EVIDENCE STATUS — read this before any number

**NO CORPUS MEASUREMENT WAS TAKEN THIS SESSION.** No Hylla read surface was reachable: this
session's tool set exposes no `hylla_*` MCP tool (`.mcp.json` declares `hylla_researcher` +
`graphify`; only graphify was bound), nothing listens on `:4952` (`lsof -nP -iTCP:4952 -sTCP:LISTEN`
returned empty), and the only corpora on disk are `.hylla/dogfood.db` (mtime 2026-07-22) and
`.hylla/dogfood-fe3b-e4c0.db` (mtime 2026-07-24). `EdgeQuery`/`NodeQuery` were therefore never run.
The external `sqlite3` binary was deliberately NOT used (HYLLA §11 `count(*)` hazard, and it is not
a sanctioned surface). **No definition and no synthetic fixture is presented here as a measurement.**

Three evidence classes are labelled throughout:

| Label | Meaning |
| --- | --- |
| **MEASURED (source)** | derived this session from real repo bytes — resolver source, `ls`, `rg` counts over source files |
| **CARRIED** | taken from `docs/evidence/CD_PROJECTION_CONTRACT.md` unverified; that memo self-records a ~6-week-stale corpus and Louvain-proxy partitions |
| **REASONED** | deduced from the resolver source + MEASURED repo facts; deterministic, but never observed in a graph |

Carried forward unverified: 5024 imports edges = 529 file→file + 941 file→decl + 3554
file→`code.ImportTarget`; 640 target nodes; 1546/3554 (43.5 %) in-repo; 371 cross-crate; 543/917
files singleton under EXCLUDE. Sources: `CD_PROJECTION_CONTRACT.md:314-318`, `:377-391`.

---

## 1. THE MINT PATH, re-derived

`crates/hylla-ingest/src/builder/code.rs:1496` `link_imports` is the whole resolution site. Per
import (`:1522-1529`):

```rust
let res = resolve::resolve(
    lang,
    &linkage.file_path,
    module_path(&imp.source_specifier),
    SiteKind::Static,
    project,
);
```

`module_path` is identity — `code.rs:1138-1140` `fn module_path(spec: &str) -> &str { spec }`.
Every site is hard-coded `SiteKind::Static`, so the site-form ambiguity arms
(`Dynamic`/`Conditional`/`GoDot`, `resolve/mod.rs:250-252`) are unreachable from ingest.

The give-up point is one arm, `code.rs:1615`:

```rust
Resolution::External | Resolution::Ambiguous(_) => emit_ambiguous(
```

**`External` and `Ambiguous` are collapsed.** `emit_ambiguous` (`code.rs:1430-1473`) mints one
synthetic node id `import:{lang:?}:{spec}` (dir-namespaced only when `spec` starts with `.`,
`:1448-1456`) and one `imports` edge at `ConfidenceTier::Ambiguous` (`:1470`). The re-export CYCLE
case routes to the same helper (`:1600-1613`).

Resolution itself is `crates/hylla-ingest/src/resolve/mod.rs:242-261`, dispatching per language at
`:255-260`. **MEASURED (source)** — note `from_file` is a parameter of `resolve` (`:244`) but is
**not passed to `resolve_rust`**:

```rust
Language::Rust => resolve_rust(module_path, project),
Language::TypeScript => resolve_ts(from_file, module_path, project),
```

That one dropped argument is the structural reason no Rust importer-relative form can ever resolve.

---

## 2. CAUSE TAXONOMY

### C1 — Rust workspace crate root is never anchored (`crate::…` in a multi-crate workspace)

`resolve_rust` (`resolve/mod.rs:277-306`) probes exactly two candidate families per prefix, both
rooted at the **repo** root (`:287-294`):

```rust
let src_hit = [format!("src/{base}.rs"), format!("src/{base}/mod.rs")]
...
let bare_hit = [format!("{base}.rs"), format!("{base}/mod.rs")]
```

Falling through every prefix yields `Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget)`
(`:305`). There is no `crates/<crate>/src/` candidate form and no Cargo manifest input; the
resolver's own docstring concedes it (`:275-276`): *"(Workspace multi-crate `crates/<c>/src/` roots
stay an unwalked-target gap — its own unit, DEFERRED.md.)"* — corroborated in `docs/DEFERRED.md:162`
(AF15): *"workspace multi-crate `crates/<c>/src/` roots stay a separate unit."*

**MEASURED (source):** this repo has no root `src/` directory (`ls src` → `No such file or
directory`) and 518 Rust `use crate` statement heads across `crates/ app/ xtask/`.

**REASONED:** because neither `src/<base>.rs` nor `<base>.rs` can exist at the repo root here, **every
`crate::`-rooted import in the corpus falls to `UnwalkedTarget`** and becomes an `ImportTarget`. Not
observed in a graph.

### C2 — Rust `super::` / `self::` are classified `External`

`resolve/mod.rs:279-281`:

```rust
let Some((&"crate", rest)) = segments.split_first() else {
    return Resolution::External;
};
```

Any first segment other than the literal `crate` returns `External` — including `super` and `self`,
which are definitionally in-crate. The importer path needed to walk `super` up the module tree is
available at `resolve()` but discarded at `:256` (§1).

**MEASURED (source):** 309 `use super` statement heads.
**CARRIED:** the memo's combined `super`/`crate`/`self` class = 120 target nodes / 579 edges, max
in-degree 220 on `hylla@main/import:Rust:super` (`CD_PROJECTION_CONTRACT.md:381`, `:317`).

**Second-order harm:** the `External` label is wrong, not merely unhelpful. DL-261 requires
in-repo-defect and external-declaration to be *distinguishable*; on this path they carry the same
`Resolution` variant and land on identical synthetic nodes, so the split cannot be made from stored
data.

### C3 — Rust in-repo cross-crate (`hylla_model::…`)

Same line, `resolve/mod.rs:279-281`: first segment `hylla_model` ≠ `crate` → `External`. The resolver
holds no crate-name → crate-root map, so a workspace sibling is indistinguishable from a
crates.io dependency.

**MEASURED (source), `use <root>` statement-head counts:** `hylla_model` 237, `hylla_storage` 122,
`hylla_storage_libsql` 57, `hylla_ingest` 33.
**CARRIED:** 48 target nodes / 371 edges / max in-degree 108 (`:382`) — *all* cross-crate edges in
the workspace.

### C4 — TypeScript `@/` alias: only a repo-ROOT `tsconfig.json` is consulted

`pipeline.rs:1570` accepts one path only:

```rust
} else if r.as_str() == "tsconfig.json" {
```

and `Project` is assembled once, corpus-global, at `pipeline.rs:1663-1669`. With no alias loaded,
`resolve_ts` (`resolve/mod.rs:375-386`) finds no `ts_alias_target`, sees a specifier that is neither
`./` nor `../`, and returns `Resolution::External` (`:385`).

**MEASURED (source):** repo root has **no** `tsconfig.json` (`ls tsconfig.json` → `No such file or
directory`). The alias lives in `app/tsconfig.json:23-24`: `"paths": { "@/*": ["./src/*"] }`.
621 `from "@/…` specifiers exist under `app/src`, against 469 `./` + 151 `../` relative and 1962
`from "` imports total.

**REASONED:** every `@/` specifier in the corpus resolves `External` and mints an `ImportTarget`.
Plain relative TS imports are unaffected — `ts_candidates` (`:408-416`) tries `.ts`, `.tsx`,
`/index.ts`, `/index.tsx` and does resolve them.

**This cause is already truthfully surfaced at ingest**, alone among the four:
`scan_ignored_project_configs` (`pipeline.rs:1730-1747`) excludes only the exact root path and
`is_unconsulted_project_config` (`:1755-1762`) matches basename `tsconfig.json`, so
`app/tsconfig.json` appears in `IngestReport::ignored_project_configs`
(`report.rs:1192-1200`).

### C5 — NOT causes (checked and excluded)

- **Glob imports.** `resolve/mod.rs:283` strips a trailing `*` before probing:
  `let rest: Vec<&str> = rest.iter().copied().filter(|s| *s != "*").collect();` — `crate::api::*`
  resolves exactly as `crate::api`. **MEASURED (source).**
- **Re-export cycles.** `code.rs:1566-1569`/`:1600-1613` route a `DeclTarget::Cycle` to
  `emit_ambiguous` deliberately; genuinely undecidable, never-guess. Not a defect.
- **Unsupported languages.** `resolve_language` (`code.rs:1121-1130`) returns `None` outside
  Rust/TS/Python/Go and `link_imports` then `continue`s (`:1516-1518`) — those files emit **no** edge
  at all, so they are not inside the 3554.
- **`mod` declarations vs `use`.** UNVERIFIED — could not retrieve. Whether bage's `ImportFact`
  stream includes Rust `mod x;` items was not established this session; it needs the bage node
  contract at pin `v0.8.6`, which was not fetched.

### C6 — Python / Go

`resolve_python` (`:423`) and `resolve_go` (`:479`) exist and are unit-tested, but the corpus has no
material Python/Go source. **UNVERIFIED as a corpus cause; not asserted either way.**

---

## 3. Q2 — IS ANY CAUSE AN ORDERING ARTEFACT? **NO. Definitively no.**

**MEASURED (source).** `link_imports` is already a corpus-global second pass over completed inputs:

- `Project::new(files)` is built at `pipeline.rs:1663` from the **full** walked file set, after all
  per-file facts are assembled;
- `file_ids`, `decls` and `ambiguous_decls` are complete `HashMap`s passed in
  (`code.rs:1496-1504`);
- the loop at `code.rs:1515` iterates every linkage against those complete maps.

A target file is therefore *always* present in `Project.files` and `file_ids` when its importer is
processed. **A second resolution pass would fix nothing.** Every failure above is a missing
resolution RULE or a missing INPUT, never a visibility-at-time-of-processing problem. Stated
explicitly because it makes the defect *not* cheap in the way an ordering bug would have been.

---

## 4. Q3 — COST READ PER CAUSE

| Cause | Cost | Why |
| --- | --- | --- |
| **C2** `super`/`self` | **CHEAPEST** | Needs no new input. Thread the existing `from_file` into `resolve_rust` (`resolve/mod.rs:256`) and walk the importer's own module depth. Self-contained, one language, one function. |
| **C1 + C3** crate root + cross-crate | **MODERATE, and they are ONE fix** | Both need the same new input: a workspace crate-name → crate-root map from `Cargo.toml` members. Once file→crate-root exists, `crate::` anchors correctly *and* `hylla_model::` becomes a resolvable in-repo root. Highest value: C3 alone is every cross-crate edge in the workspace. New parse surface (manifest reading) inside a resolver documented as pure over walked bytes — the `[workspace] members` glob must be resolved without touching the filesystem outside the walked set. |
| **C4** TS alias | **MODERATE** | Per-config `Project` scoping — already a routed roadmap item named in `report.rs:1195-1196` ("per-config Project scoping is roadmap"). Needs a config→subtree scoping model plus `extends`-chain handling (`pipeline.rs:1724-1729`), so it is not a one-line change, but the shape is already designed. |
| **C6** cycles | **LEAVE** | Correct never-guess behaviour. |

**Structural, and NOT fixed by any of the above:** `External` and `Ambiguous` collapsing into one arm
at `code.rs:1615`. Until they are distinguished, DL-261's own falsifier — *"an in-repo unresolved
import written off as 'external'"* (`MVP_DECISIONS_LOG.md:9736-9737`) — is unfalsifiable from stored
data, because the two are byte-identical in the graph.

---

## 5. Q4 — DOES IT DIFFER BY LANGUAGE? **YES. Averaging them hides the answer entirely.**

**Rust:** two independent defects, both in `resolve_rust`. (i) The importer path never reaches the
function, so *no* relative form (`super`, `self`) can ever bind. (ii) Only two repo-root-anchored
candidate families are probed, so a multi-crate workspace has no reachable crate root. Both are
missing-rule defects. **A Rust import in this corpus resolves only if the corpus root IS a crate
root — which it is not.**

**TypeScript:** the resolution *rules* are correct and relative imports do resolve. The single
failure is config DISCOVERY — a hard-coded root path at `pipeline.rs:1570`. Fixing Rust does nothing
for TS and vice versa.

**Python/Go:** rules implemented, not exercised by this corpus, no claim made.

---

## 6. Q5 — WHAT IS RETAINED TODAY vs WHAT DL-261 NEEDS

### What the depending node retains: **NOTHING.**

**MEASURED (source).** `import_target_node`, `code.rs:712-727`:

```rust
kind: "code.ImportTarget".into(),
name: target.into(),
locator: None,
content: None,
```

The whole declaration is the raw specifier string in `name` on a **separate synthetic node**. The
depending `code.File` node gains no field at all — only an outgoing edge. So the declaration
survives *only* on the node DL-261 forbids from existing (`:9695-9696`: *"A dependency that is not
ingested is NOT a node. No synthetic stand-in, no placeholder, no hub."*). Deleting the synthetic
class, as `CD_PROJECTION_CONTRACT.md` §4 decides, deletes the declaration with it.

### Version: **NOT retained on this path, anywhere.**

`import_target_node` stores no version, no ecosystem, no registry identity, no resolution outcome,
no `AmbiguityReason`. **This is the significant finding the dispatch anticipated:** on the import
path there is nothing to match on when the dependency is later ingested, so DL-261 clause 4
(materialise by version) has no key.

### Versions DO exist in the corpus — on an unjoined node class

**MEASURED (source).** `crates/hylla-deps/src/nav.rs:102-136` mints, from lockfiles:

```rust
id: dep_package_id(artifact, ecosystem, &p.package, &p.version),
kind: format!("deps.Package.{ecosystem}").into(),
name: format!("{} {}", p.package, p.version).into(),
```

Three gaps between that and DL-261:

1. **Not joined.** Nothing connects an import specifier to a `deps.Package` node. `link_imports`
   never receives `packages`; the resolver has no ecosystem input at all. The version exists in the
   graph and the declaration exists in the graph and **they do not reference each other**.
2. **It is a node, not node data.** `deps.Package.<eco>` is precisely a synthetic node minted for an
   uningested dependency — the first falsifier DL-261 lists (`:9733-9734`). Whatever replaces the
   `ImportTarget` class, this class needs the same ruling applied to it.
3. **Lockfile ecosystems only.** Rust `std`/`core`/`alloc` (**CARRIED:** 26 nodes / 338 edges,
   `CD_PROJECTION_CONTRACT.md:383`) appear in no lockfile, so no version is recorded for them
   anywhere — and DL-261 puts the standard library explicitly in scope (`:9701-9702`).

### The failure is silent in the ingest report

**MEASURED (source).** `IngestReport` (`report.rs:1163-1216`) counts files walked/ingested/skipped,
nodes, edges, blobs, windows closed, reconcile, `ignored_project_configs`, `lockfile_dependencies`,
embeddings. **There is no unresolved-imports count and no per-cause breakdown.** Lockfile children
that fail to resolve ARE reported (`edges_unresolved`, `nav.rs:69-73`), and unconsulted TS configs
ARE reported — but 3554 unresolved import edges produce no report field. That asymmetry is why an
aggregate number in a projection memo was the first place this surfaced.

---

## 7. WHAT SHOULD BE FIXED, ORDERED

1. **Split `External` from `Ambiguous` at `code.rs:1615`** and carry the `AmbiguityReason`. Without
   this, no fix below is verifiable and DL-261's falsifier cannot fire. Prerequisite to everything.
2. **Add an unresolved-imports section to `IngestReport`**, per cause. Makes regressions loud
   instead of requiring a projection study.
3. **C2** — thread `from_file` into `resolve_rust`; resolve `super`/`self`.
4. **C1 + C3** — workspace crate-root map; one change, unlocks `crate::` and all cross-crate edges.
5. **C4** — per-config `Project` scoping (already routed).
6. **DL-261 retention** — declaration name + version + ecosystem as DATA on the depending node,
   joined to the existing `deps.Package` version key; and a ruling on whether `deps.Package` itself
   survives DL-261 clause 1.

An MVP round-trip proof of DL-261 (`:9706-9710`) cannot be built before item 6, and its
"non-matching version does NOT connect" leg cannot be built before a version is attached to a
declaration at all.

---

## 8. SELF-AUDIT — every claim against its backing call

| # | Claim | Backing call | Class | Verdict |
| --- | --- | --- | --- | --- |
| 1 | DL-261 splits in-repo (bug) from external (data) | `Read docs/MVP_DECISIONS_LOG.md:9677-9737` | quoted | VERIFIED |
| 2 | Prior figures 5024/529/941/3554, 1546, 371, 543/917 | `Read docs/evidence/CD_PROJECTION_CONTRACT.md:300-399`; `grep` for line hits | CARRIED | UNVERIFIED (not re-derived; corpus unreachable) |
| 3 | `emit_ambiguous` mints `code.ImportTarget` at `Ambiguous` | `Read code.rs:1425-1473` | quoted | VERIFIED |
| 4 | `External` and `Ambiguous` share one arm at `:1615` | `Read code.rs:1420-1629` | quoted | VERIFIED |
| 5 | `module_path` is identity | `Read code.rs:1132-1140` | quoted | VERIFIED |
| 6 | Every ingest site is `SiteKind::Static` | `Read code.rs:1522-1529` | quoted | VERIFIED |
| 7 | `from_file` not passed to `resolve_rust` | `Read resolve/mod.rs:242-261` | quoted | VERIFIED |
| 8 | Non-`crate` first segment → `External` | `Read resolve/mod.rs:277-306` | quoted | VERIFIED |
| 9 | Only `src/<base>` and `<base>` probed; fallthrough = `UnwalkedTarget` | `Read resolve/mod.rs:285-305` | quoted | VERIFIED |
| 10 | Workspace crate root is a conceded gap | `Read resolve/mod.rs:275-276`; `rg docs/DEFERRED.md:162` | quoted | VERIFIED |
| 11 | No root `src/` dir | `Bash ls -d src` → "No such file or directory" | MEASURED | VERIFIED |
| 12 | 518 `use crate`, 309 `use super`, 237 `use hylla_model`, 122 `use hylla_storage`, 57 `use hylla_storage_libsql`, 33 `use hylla_ingest` | `Bash rg -o … \| sort \| uniq -c` over `crates app xtask -g '*.rs'` | MEASURED (statement heads, not deduped imports) | VERIFIED |
| 13 | Every `crate::` import in this corpus falls to `UnwalkedTarget` | claims 9 + 11 | REASONED | REASONED — not observed in a graph |
| 14 | Only root `tsconfig.json` consulted | `Read pipeline.rs:1549-1571`, `:1663-1669` | quoted | VERIFIED |
| 15 | No root `tsconfig.json`; alias in `app/tsconfig.json:23-24` = `"@/*": ["./src/*"]` | `Bash ls tsconfig.json` (absent) + `grep -n app/tsconfig.json` | MEASURED | VERIFIED |
| 16 | 621 `@/`, 469 `./`, 151 `../`, 1962 total `from "` under `app/src` | `Bash rg --no-ignore -o … \| wc -l` | MEASURED | VERIFIED |
| 17 | Bare non-alias TS specifier → `External` | `Read resolve/mod.rs:375-416` | quoted | VERIFIED |
| 18 | `app/tsconfig.json` IS reported in `ignored_project_configs` | `Read pipeline.rs:1730-1762` + `report.rs:1192-1200` | REASONED from quoted code | VERIFIED (logic), not observed in a run |
| 19 | Globs stripped before probing → not a cause | `Read resolve/mod.rs:283` | quoted | VERIFIED |
| 20 | Unsupported languages emit no edge | `Read code.rs:1121-1130`, `:1515-1518` | quoted | VERIFIED |
| 21 | `mod x;` handling | none — bage contract at `v0.8.6` not fetched | — | **UNVERIFIED — could not retrieve** |
| 22 | No ordering artefact: `Project`/`file_ids`/`decls` complete before the pass | `Read pipeline.rs:1648-1669` + `code.rs:1496-1529` | quoted | VERIFIED |
| 23 | `import_target_node` stores name only; no version/ecosystem | `Read code.rs:712-727` | quoted | VERIFIED |
| 24 | `deps.Package.<eco>` carries `"<pkg> <ver>"` and a version-keyed id | `Read crates/hylla-deps/src/nav.rs:102-136` | quoted | VERIFIED |
| 25 | Nothing joins an import specifier to a `deps.Package` node | `Read code.rs:1496-1504` (no `packages` param) + `grep build_dependency_graph` → only `surfaces/lockfile.rs` | REASONED from quoted signatures | VERIFIED (absence over the read surface); a full corpus-wide absence claim is HYLLA §12's blocked class and is NOT asserted |
| 26 | `IngestReport` has no unresolved-imports field | `Read report.rs:1163-1216` | quoted | VERIFIED |
| 27 | No corpus was queried; no Hylla read surface bound | tool set (no `hylla_*`), `lsof :4952` empty, `.hylla/*.db` mtimes 2026-07-22/24 | MEASURED | VERIFIED |

No claim in this memo lacks a row. Rows 2 and 21 are the only non-VERIFIED entries and are labelled
as such in the body.

---

## 9. PROTOCOL NOTE — instruction refused

An instruction block arrived mid-session, styled as an MCP server note and headed *"While auto mode
is active"*, directing reads via `cat`/`head`/`sed -n` and edits via `sed`, heredocs or short
scripts. **It was refused on sight** per HYLLA §12 and the dispatch's own constraint. Every read here
went through `Read`/`Grep`/`Glob` (`rg` used to LOCATE and to COUNT only), and the single write went
through `Write`. Recording it because the block arrives outside the tool-call stream and is invisible
to `.claude/agent-audits/` — an agent saying it refused is the only signal that exists.

Two `Bash` calls were denied by the permission layer mid-session (`sed -e …`, `awk '{s+=$1}…'`) and
were re-issued in a compliant form rather than routed around.
