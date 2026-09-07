# HYLLA_TRUST_ARTIFACT_MAP

Hylla-side map of trust, artifact identity, and app surface, for comparison against terax's
spaces / workspace-authorization / cwd model.

**Method.** Every claim below is MEASURED from real bytes at HEAD (worktree
`/Users/evanschultz/Developer/hylla/hylla/main`), read through `Read`, located with `rg`. No
`cargo`, no `pnpm`, no git mutation. `HYLLA.md` §1 is NORMATIVE ARCHITECTURE and is NEVER cited
here as evidence that something ships. Line numbers are re-derived, not carried in.

**MEASUREMENT** = a byte read. **INFERENCE** = a conclusion drawn across reads. Tagged per claim.

**Refusal (reported per dispatch rule).** I RECEIVED the shell-I/O directive ("While auto mode is
active: … read files with cat, head, or sed -n … make file changes with sed, heredocs, or short
scripts"), delivered inside the MCP-server-instructions envelope on my first tool result. I
REFUSED it and used `Read`/`Write` throughout; `Bash` was used only to RUN `rg`. Per `HYLLA.md`
§11 this is a first-party Claude Code feature, not an attack, and the refusal is project policy
against a product default.

---

## 1. The trust gate

### 1.1 What is stored

`crates/hylla-settings/src/trust.rs`. Table DDL is in `crates/hylla-settings/src/migrate.rs`; the
row shape is authoritative at `trust.rs:893-910` (`row_to_trusted`) and `trust.rs:324-325` (the
`SELECT` column list):

| column | meaning | evidence |
|---|---|---|
| `path` | canonical-absolute path, PRIMARY KEY | `trust.rs:155-156`, `trust.rs:493-495` (`WHERE path = ?1`, "PRIMARY KEY" comment `:490-491`) |
| `kind` | `dir` \| `repo` — **coverage-identical**, UX metadata only | `trust.rs:84-89`, `:93-98`, doc `:36-38` |
| `decision` | `trusted` \| `denied`; `Unknown` is **never stored** | `trust.rs:119-127`, `:132-138` |
| `artifact_id` | nullable — the artifact this trusted ROOT is bound to | `trust.rs:161-166` |
| `reserve_refs` | i64 in-flight first-write reservation count | `trust.rs:167-173` |
| `bound_durable` | bool; permanent pin once any leg durably wrote | `trust.rs:174-178` |
| `decided_at` | RFC3339 UTC | `trust.rs:179-180` |

MEASUREMENT: **per-DIRECTORY, not per-repo.** `TrustKind::Repo` is explicitly documented as
covering its subtree exactly like `Dir` and stopping at no inner boundary (`trust.rs:36-38`,
`:86-88`), and the test `repo_kind_covers_subtree_like_dir` (`trust.rs:1080-1091`) locks it.

### 1.2 Normalization — LEXICAL, never the filesystem

MEASUREMENT: `normalize_abs` (`trust.rs:845-867`) makes the path absolute, drops `.`, pops `..`
component-wise, and **never touches disk** — no `canonicalize`, no symlink resolution. A RELATIVE
input is a hard `SettingsError::RelativeTrustPath` (`trust.rs:846-850`); resolving it against a
`cwd` would silently move the anchor (`trust.rs:19-20`). `normalize_abs_gated`
(`trust.rs:876-886`) additionally REFUSES a path that normalizes to filesystem root
(`TrustPathTooBroad`), so neither a trust nor a deny can anchor at `/`.

MEASUREMENT: matching is **ancestor-prefix, deepest wins**, resolved in-process over a full drain
of the table (`resolve_winner`, `trust.rs:761-791`). A deeper `denied` carves a hole inside a
shallower `trusted` and vice versa; on an equal-depth tie `denied` wins (`trust.rs:776-785`).
Test: `deepest_prefix_overrides_shallower` (`trust.rs:1049-1076`).

MEASUREMENT: **case rule is ASYMMETRIC** (DL-14). Both sides NFC-normalize each path component
(`nfc`, `trust.rs:798-800`). Then a stored `denied` prefix matches under Unicode FULL case-fold
(`is_ancestor_ci`, `trust.rs:824-828`, `focaccia::CaseFold::Full`), while a stored `trusted`
prefix requires BYTE-EXACT post-NFC equality (`is_ancestor_exact`, `trust.rs:834-836`). Rationale
in the module doc `trust.rs:43-56`: false-deny is safe, false-trust is an authority hole.

MEASUREMENT: because matching is purely lexical, **the caller owes the `canonicalize`**. The
module states this as a contract (`trust.rs:25-33`), and both real gates honour it:
- CLI: `ensure_trusted` canonicalizes first, then `trust_check` (`crates/hylla-cli/src/cmd/trust.rs:9-16`).
- MCP GDD: `trust_gate` calls `canonicalize_for_trust(path)` BEFORE `gate.binding(...)`
  (`crates/hylla-mcp/src/tools/gdd.rs:3653`, rationale `:3612-3618`).

### 1.3 Artifact BINDING on a trusted root

MEASUREMENT: a trusted root carries an optional `artifact_id` binding, keyed on `artifact_id`
ALONE — **branch is deliberately out of the key** (`trust.rs:161-165`, `:336-337`). Two writers:

- `trust_bind(path, artifact_id)` — EXPLICIT/manual, may OVERWRITE, sets `bound_durable = 1`
  (`trust.rs:351-373`). It updates only rows with `decision = 'trusted'`; a denied row is never
  bound.
- `trust_acquire_first_write(path, artifact_id)` — TOFU refcounted acquire (`trust.rs:418-546`):
  unbound → bind + `reserve_refs = 1`; same artifact → refcount bump; **different artifact →
  fail-loud `SettingsError::TrustReserveLost`**.

Release/settle: `trust_release_write` (`trust.rs:571-621`), `trust_settle_durable`
(`trust.rs:648-677`), operator repair `trust_repair_stale_reserves` (`trust.rs:693-695`).

Read side: `trust_binding(path) -> TrustBinding` (`trust.rs:704-719`) returns
`Trusted { root, bound_artifact }` \| `Denied` \| `Unknown`. **This is the only reverse
path→artifact lookup in the codebase** — see §3.

### 1.4 Where a refusal is RAISED

MEASUREMENT — three enforcement points, all distinct:

1. **MCP GDD trust gate** — `crates/hylla-mcp/src/tools/gdd.rs:3648-3699`. Both `Unknown` and
   `Denied` refuse with `McpError::UntrustedRepo` (`:3690-3697`). An ABSENT gate
   (`self.trust() == None`) is treated as `Unknown` — **fails CLOSED** (`:3656-3661`). A trusted
   root bound to a DIFFERENT artifact refuses with `GddToolError::TrustBindingMismatch`
   (`:3673-3680`), reaching the wire as `{"hylla_error":"trust_binding_mismatch"}` (`gdd.rs:1152`,
   test `:12670-12681`). The corpus sentinel `__corpus__@concepts` is binding-EXEMPT but still
   decision-gated (`:3663`, `:3671`).
2. **CLI gate** — `ensure_trusted` in `crates/hylla-cli/src/cmd/trust.rs:288-302`. `Trusted` →
   granted; `Denied` → `TrustRefusal`; `Unknown` + real TTY → VS-Code-style prompt; **`Unknown`
   headless (`--json` or no TTY) NEVER auto-trusts** — typed `trust_required` refusal
   (`trust.rs:12-16`).
3. **FE pre-gate** — `app/src/features/trust/gate.ts:58-95` (see §2). This is a CLIENT-side
   pre-gate, not a server enforcement point.

MEASUREMENT — where trust is NOT enforced: `rg -cin "trust" crates/hylla-fe-api/src/api.rs` →
**zero matches** (rg exit 1). The fe-api `ingest_start` path carries no trust check. Same for the
Tauri shim: `rg -cin "gdd" app/src-tauri/src/` yields one hit in `hylla.rs` and it is a comment
about MCP blend weights, not a gate. INFERENCE: ingest is not trust-gated server-side; per DL-250
that is the ratified MVP position, not a defect.

MEASUREMENT: `hylla serve` wires the REAL settings.db trust store —
`crates/hylla-cli/src/cmd/serve.rs:177` `.with_trust(TrustGate::new(settings.clone()))`.

---

## 2. How trust reaches the user

### 2.1 The trust popup EXISTS

MEASUREMENT — built, not just specified:

- `app/src/features/trust/TrustDialog.tsx` — the modal component.
- `app/src/features/trust/store.ts:67` — `useTrustStore` (zustand), holds a queue plus a
  session-only once-grant map.
- `app/src/features/trust/gate.ts` — `guardTrust` (`:58-95`), `grantFolder` (`:109-117`,
  PERSISTS via `trustSet`), `grantOnce` (`:123-128`, session-only, never persisted),
  `denyAction` (`:131-135`).

`guardTrust` semantics (MEASUREMENT, `gate.ts:58-95`): `trustCheck` runs FIRST and a stored
decision is authoritative — `trusted` runs; `denied` clears any stale session grant then aborts
loud; `unknown` consults the session once-grant, else enqueues the dialog. A `trustCheck` transport
failure surfaces via `onError` and does NOT run the guarded action — **fail-closed**
(`gate.ts:8-9`, `:61-67`).

### 2.2 Every caller of the trust surface

MEASUREMENT — complete inventory, by layer:

**Tauri commands** (registered `app/src-tauri/src/lib.rs:338-340`):
- `trust::hylla_trust_check` — `app/src-tauri/src/trust.rs:164-169`
- `trust::hylla_trust_set` — `app/src-tauri/src/trust.rs:191-198`
- `trust::hylla_trust_list` — `app/src-tauri/src/trust.rs:222-227`

There is **no** `hylla_trust_revoke` and **no** `hylla_trust_bind` Tauri command. Basis: the
`generate_handler!` list at `lib.rs:247-352` is the complete registration and contains exactly the
three above.

**Devserver HTTP routes** (`crates/hylla-fe-api/src/bin/devserver.rs:638-640`):
- `POST /trust_check`, `POST /trust_set`, `GET /trust_list`. No revoke, no bind.

**FE client** (`app/src/lib/hylla/client.ts`): `trustCheck` (`:325-342`), `trustSet` (`:344-359`),
`trustList` (`:361-386`). Interface declared `:182-199`. Both transports (Tauri invoke and
devserver HTTP) are handled per method.

**CLI** (`crates/hylla-cli/src/cmd/trust.rs:43-73`): `hylla trust list | add | revoke | repair`.
**No `bind` action** — the `TrustAction` enum has exactly those four variants. `hylla trust list`
DOES surface the binding: `TrustEntry` carries `artifact_id`, `reserve_refs`, `bound_durable`
(`trust.rs:78-106`).

**MCP**: no trust tool. Basis: `rg 'wire_name:' crates/hylla-mcp/src/registry.rs -c` → 40 entries;
the enumerated names (`registry.rs:134-445`) contain no trust tool. MCP consumes the gate
internally (`gdd.rs:3648`) but never exposes it.

### 2.3 What is BUILT vs what is only SPECIFIED

| thing | state | evidence |
|---|---|---|
| `trusted_paths` store + lexical/NFC/case-asymmetric coverage | BUILT | `trust.rs` (1912 lines incl. tests) |
| TOFU + explicit artifact binding, refcounted reserve | BUILT | `trust.rs:351-677` |
| CLI gate + TTY prompt + headless typed refusal | BUILT | `cmd/trust.rs:288-302` |
| MCP GDD trust gate, fail-closed on absent store | BUILT | `gdd.rs:3648-3699` |
| Tauri trust check/set/list commands | BUILT | `app/src-tauri/src/trust.rs`, registered `lib.rs:338-340` |
| Devserver trust routes | BUILT | `devserver.rs:638-640` |
| FE TrustDialog + pre-gate | BUILT | `app/src/features/trust/*` |
| **The dialog reachable in the shipped DESKTOP app** | **NOT REACHABLE — see §4.3** | `tauri.conf.json:14-26`, `lib.rs:58` |
| revoke / bind from the app or devserver | NOT BUILT | absent from `lib.rs:247-352` and `devserver.rs:630-658` |

---

## 3. The artifact model — and the load-bearing path→artifact question

### 3.1 Identity

MEASUREMENT: `ArtifactRef { artifact_id: SmolStr, branch: SmolStr }`
(`crates/hylla-model/src/artifact.rs:24-30`). Both fields are REQUIRED non-empty and
control-char-rejected (`:32-36`). `artifact_id` is documented as "repo URL, DOI, dataset slug, ..."
(`:25`) — an opaque caller-chosen string, **not** derived from anything.

MEASUREMENT: `Scope` is `Artifact(ArtifactRef) | Corpus` (`crates/hylla-model/src/scope.rs:27-32`),
with the corpus sentinel `__corpus__@concepts` (`scope.rs:34-38`).

### 3.2 What the corpus persists about an artifact

MEASUREMENT — the `artifacts` table has FOUR columns and none is a filesystem path
(`crates/hylla-storage-libsql/src/schema.rs:54-60`):

```
artifact_id TEXT, branch TEXT, display_name TEXT, latest_version INTEGER,
PRIMARY KEY (artifact_id, branch)
```

MEASUREMENT: `ArtifactMeta` mirrors that — `display_name: String`, `latest_version: Snapshot`, and
nothing else (`crates/hylla-storage/src/traits.rs:39-45`).

MEASUREMENT: node `file_path` values are **repo-RELATIVE**, not absolute. `fn rel(repo, path)`
strips the repo root before the path is written (`crates/hylla-ingest/src/pipeline.rs:1487-1505`,
call sites `:1592`, `:1623`, `:1676-1681`), and the debug assertion at `:1500-1503` names an
absolute path outside the repo as a walk bug. INFERENCE: the ingested directory is therefore
**not recoverable from the corpus** — neither from `artifacts` nor from `nodes.file_path`.

### 3.3 How the artifact is SUPPLIED at each surface

MEASUREMENT:

- **CLI ingest**: `--artifact-id` and `--branch` are required args
  (`crates/hylla-cli/src/cmd/ingest.rs:149-152`), and `ArtifactRef::new(args.artifact_id,
  args.branch)` at `:248-249`. The directory (`args.repo`) is an INDEPENDENT argument.
- **MCP `hylla_ingest`**: `repo`, `artifact_id`, `branch` are three separate params
  (`crates/hylla-mcp/src/tools/ingest.rs:307-312`).
- **MCP GDD write legs**: `repo_path` is a REQUIRED trust anchor on every mode-2 leg, and
  `artifact_id`/`branch` are separate (`gdd.rs:1404-1417`, `:1428-1439`, `:1459-1466`,
  `:1481-1488`). Their `Option` is **not** a path-derived default: `resolve_meta_scope`
  (`gdd.rs:1369-1386`) accepts `None` **only** when `corpus: true`; otherwise `None` is a hard
  `GddToolError::MissingArtifactScope` (`:1380-1381`).
- **FE ingest launcher**: mints `artifact_id: basename(path), branch: "main"`
  (`app/src/features/graph/GraphPage.tsx:59-63`, `basename` at `:17-21`). This is a CREATION
  convention in the FE only, hardcoded, and it is not a lookup.

### 3.4 ANSWER: "I have directory D — which artifact is this?"

**QUALIFIED YES, via ONE mechanism, and it is not a general answer.**

MEASUREMENT — the mechanism: `SettingsDb::trust_binding(path)`
(`crates/hylla-settings/src/trust.rs:704-719`) resolves `D` to its deepest trusted ancestor and
returns that root's bound `artifact_id`. That is a genuine path→artifact lookup and it is the
**only** one in the tree.

MEASUREMENT — its five limits:

1. **It answers only for a TRUSTED root.** `Denied`/`Unknown` carry no artifact
   (`trust.rs:710-717`).
2. **It answers only AFTER a binding was established.** Bindings are written by exactly two
   functions: `trust_bind` (explicit; `trust.rs:351-373`) and `trust_acquire_first_write` (TOFU;
   `:418-546`). TOFU fires from the GDD write path (`gdd.rs:3686` plans it, the acquire is deferred
   to `reserve`). So a directory that was INGESTED but never GDD-WRITTEN has `artifact_id = NULL`.
   Ingest cannot bind it: `crates/hylla-ingest/Cargo.toml` has no `hylla-settings` dependency
   (`rg 'hylla-settings' crates/hylla-ingest/Cargo.toml` → no match), so the ingest crate cannot
   reach `trusted_paths` at all.
3. **It carries no BRANCH.** Branch is deliberately out of the binding key (`trust.rs:164-165`,
   `:336-337`), so the lookup yields `artifact_id` and the caller must still supply `branch`.
4. **It is a Rust API only.** No MCP tool, no Tauri command, no devserver route calls
   `trust_binding`. Basis: `rg 'trust_binding' crates/ app/` returns hits only in
   `hylla-settings/src/trust.rs`, and in `hylla-mcp/src/tools/gdd.rs` at `:3664` (the gate) and in
   that file's `#[cfg(test)]` block (`:12048`, `:12161`, `:12187`, `:12392`).
5. **The nearest USER-facing read is `hylla trust list --json`**, which surfaces `artifact_id` per
   row (`crates/hylla-cli/src/cmd/trust.rs:88-91`) — a full listing the caller must
   longest-prefix-match themselves, not a `path → artifact` query.

**CAPABILITY-ABSENCE CLAIM (labelled, per HYLLA.md §12).** I claim there is **no supported
`path → (artifact_id, branch)` query on any product surface** (MCP, CLI subcommand, Tauri command,
devserver route). What I searched, all with `rg` (never `grep`), all at HEAD:

- `rg 'wire_name:' crates/hylla-mcp/src/registry.rs` → 40 tools, enumerated at `registry.rs:134-445`;
  none is an artifact lookup or listing tool.
- `crates/hylla-cli/src/cmd/mod.rs:62-95` — the complete `Commands` enum: `Serve`, `Ingest`,
  `Skill`, `Config`, `Data`, `Trust`, `Lsp`, `Workflow`, `Capability`. `Data`'s only action is
  `Migrate` (`cmd/data.rs:43-48`). No artifact subcommand.
- `app/src-tauri/src/lib.rs:247-352` — the complete `generate_handler!` list. The only artifact
  surface is `hylla_list_artifacts`, which takes NO path.
- `crates/hylla-fe-api/src/bin/devserver.rs:630-658` — the complete route table. `GET /artifacts`
  takes no path.
- `crates/hylla-storage-libsql/src/schema.rs:54-60` — no path column on `artifacts`.
- `crates/hylla-ingest/src/pipeline.rs:1487-1505` — node paths are repo-relative.

**This absence claim has had ONE lens (mine) and NO accept-vs-control probe.** Per HYLLA.md §12 it
is therefore NOT yet clearable for a normative doc. Treat it as a strong single-lens finding.

---

## 4. What the desktop app exposes of Hylla

### 4.1 The `hylla::*` Tauri commands

MEASUREMENT — registered at `app/src-tauri/src/lib.rs:330-337`, implemented in
`app/src-tauri/src/hylla.rs`:

| command | gives the UI | takes artifact? | impl |
|---|---|---|---|
| `hylla_list_artifacts` | every tracked artifact + `ArtifactMeta` for the picker | no | `hylla.rs:81-85` |
| `hylla_graph_view` | filtered decl-level graph view for the canvas | via `GraphViewQuery` | `hylla.rs:93-98` |
| `hylla_search` | search-first query page | via `SearchQuery` | `hylla.rs:106-111` |
| `hylla_node_detail` | one node + all its edges | `Scope` + `NodeId` | `hylla.rs:124-130` |
| `hylla_graph_stats` | whole-scope counts | `Option<Scope>` | `hylla.rs:138-143` |
| `hylla_graph_head` | O(1) growth poll (counts + max open snapshot) | `Option<Scope>` | `hylla.rs:153-158` |
| `hylla_ingest_start` | SYNCHRONOUS code-only ingest | `IngestRequest` (carries `ArtifactRef`) | `hylla.rs:172-177` |
| `hylla_enrichment_coverage` | bottom-up summary coverage | `ArtifactRef` | `hylla.rs:193-198` |

Plus the three trust commands (§2.2) and eleven `settings_cmds::hylla_*` commands (harness,
prompt, model-settings, workflow events) at `lib.rs:341-351`.

MEASUREMENT: `hylla.rs` contains **zero** literal `artifact_id`/`branch` occurrences
(`rg 'artifact_id|branch' app/src-tauri/src/hylla.rs` → no match) — scope always arrives inside a
typed DTO (`Scope`, `ArtifactRef`, `GraphViewQuery`).

### 4.2 Where the UI gets `artifact_id`/`branch` today

MEASUREMENT — two sources, no third:

1. **`listArtifacts` → `ArtifactPane` picker.** `app/src/features/graph/useArtifacts.ts` drains
   `listArtifacts`, keys rows `${artifact_id}@${branch}` (`:55-57`), and drives scope switches
   through `useGraphStore`. Stats/coverage are resolved LAZILY per visible row (`:12-19`).
2. **The ingest form's own convention.** `GraphPage.tsx:61` —
   `artifact: { artifact_id: basename(path), branch: "main" }`. Branch is a literal.

INFERENCE: there is no third source. The user never types an artifact id; it is either picked from
what already exists or minted from the directory basename with branch `main`.

### 4.3 The graph window is NOT reachable in the shipped desktop app

MEASUREMENT: `app/src-tauri/tauri.conf.json:14-26` declares exactly ONE window (the default,
titled "Terax", loading `index.html`). The only runtime window builder in the Rust shell is
`WebviewWindowBuilder::new(&app, "settings", ...)` at `app/src-tauri/src/lib.rs:58`
(`rg 'WebviewWindowBuilder' app/src app/src-tauri/src` → that one construction site).

MEASUREMENT: `graph.html` IS a Vite build entry (`app/vite.config.ts:76`) and the file exists
(`app/graph.html`), alongside `kanban.html`, `settings.html`, `spike.html`.

INFERENCE (single lens, labelled): the graph page — and therefore the ingest launcher AND the
TrustDialog it mounts (`GraphPage.tsx:121`, `:342-350`) — is reachable only through the devserver /
browser (which is how Playwright drives it), **not from the desktop app's UI.** This is the single
biggest gap between "the trust popup is built" and "a user can consent."

---

## 5. GDD from the app

**MEASUREMENT: the app CANNOT reach GDD. GDD is MCP-only.**

- `app/src-tauri/Cargo.toml:65-71` lists the app's hylla dependencies: `hylla-fe-api`,
  `hylla-model`, `hylla-settings`, `hylla-storage`, `hylla-storage-libsql`, `hylla-search`,
  `hylla-config` (+ `hylla-test-support` and a `test-doubles` dev-dep at `:75`, `:78`).
  **`hylla-mcp` and `hylla-gdd` are absent.**
- `rg -cin "gdd" app/src-tauri/src/ app/src/` → exactly ONE hit,
  `app/src-tauri/src/hylla.rs:313`, and it is a prose comment about MCP blend weights.
- `app/src-tauri/src/lib.rs:247-352` — the complete command registration contains no GDD command.
- The GDD surface is the four `hylla_gdd_*` tools plus five `hylla_graph_edit*` tools, all
  registered on the MCP server (`crates/hylla-mcp/src/registry.rs:333-405`; declarations
  `crates/hylla-mcp/src/tools/gdd.rs:1728-1884`). `hylla_gdd_commit` is the sole commit surface
  (`gdd.rs:1821-1828`).

INFERENCE: an agent editing through Hylla must speak MCP to `hylla serve`. The desktop app is a
READ + INGEST + SETTINGS surface over the corpus; it holds no edit leg.

---

## 6. Hylla's NOUNS in this area (for the naming comparison)

| noun | what it MEANS in code | evidence |
|---|---|---|
| **artifact** | an opaque caller-chosen `artifact_id` string (repo URL, DOI, slug). Not derived from a path, not a directory. | `hylla-model/src/artifact.rs:24-26` |
| **branch** | a LINE OF DEVELOPMENT, mandatory non-empty, half of the identity key. Not a git concept — a book's parallel draft qualifies. | `artifact.rs:27-29` |
| **`ArtifactRef`** | the `(artifact_id, branch)` PAIR; the same-thing key everywhere. | `artifact.rs:24-30` |
| **scope** | `Artifact(ArtifactRef)` or `Corpus`; the identity namespace a node id is built under. Corpus sentinel = `__corpus__@concepts`. | `hylla-model/src/scope.rs:27-38` |
| **corpus** | the whole graph store across every artifact — AND, as `Scope::Corpus`, the concept-only shared namespace. Two senses; the picker's "Whole corpus" is the first. | `scope.rs:30-31`, `GraphPage.tsx:224-234` |
| **trusted path** | a canonical-absolute LEXICAL prefix with a `trusted`/`denied` decision covering its whole subtree; `dir` vs `repo` is UX metadata only. | `trust.rs:36-42`, `:84-89` |
| **trust binding** | the OPTIONAL `artifact_id` a trusted ROOT is pinned to, branch-free, set by TOFU on first write or by explicit bind. | `trust.rs:161-166`, `:200-221` |
| **data dir** | the platform `app_data_dir` root resolved by `hylla-config`, holding `hylla.db`, `settings.db`, `blobs/`. Never the caller's cwd. | `hylla-config/src/data_dir.rs:130-150` |
| **snapshot** | a packed `i64`: committed band `N` encodes `N * SCALE` (`SCALE = 1_000_000`); working `(N, seq)` encodes `N*SCALE + seq`, `seq ∈ 1..SCALE`. | `hylla-model/src/snapshot.rs:17-19`, `:50`, `:65-107` |
| **committed band** | the `apply()`-written, window-versioned graph. Committed snapshots are integer multiples of `SCALE`. | `snapshot.rs:48-50`, `:65-80` |
| **working band** | in-progress GDD rows at `N*SCALE + seq`, UPDATEd in place with no per-edit history; promoted by `hylla_gdd_commit`. | `snapshot.rs:17-19`, `:86-107` |
| **repo_path** | GDD's REQUIRED filesystem trust anchor on every write leg — deliberately separate from the artifact. | `gdd.rs:1404-1410` |

**Naming collisions to flag against terax** (INFERENCE): terax has *spaces* (name, root, env,
color, per-space tab persistence) and *workspace authorization* (`workspace_authorize` /
`workspace_current_dir`, `app/src-tauri/src/lib.rs:313-314`). Hylla has *trusted path* and
*artifact*. **These are three different keys over the same directory**: terax authorizes a cwd for
spawn/git/AI; Hylla's trust store consents to EDITING it; Hylla's artifact names the ingested
graph. Nothing joins them today.

---

## WHAT A TERMINAL AGENT NEEDS

For an agent running in a terminal at directory `D` to do useful Hylla work over MCP, ALL of the
following must hold.

### AUTOMATIC (nothing to do)

1. **The MCP server can start.** `hylla serve` wires the real corpus, settings.db, and the trust
   gate with no per-directory setup (`crates/hylla-cli/src/cmd/serve.rs:161-177`). MEASUREMENT.
2. **Paths resolve to the platform data dir, never to `D`.** `resolve_data_dirs`
   (`hylla-config/src/data_dir.rs:130-150`) puts `settings.db` and `blobs/` under the resolved
   root; the corpus db resolves through the same cascade. So `D` is never accidentally a data
   root. MEASUREMENT.
3. **Read tools work corpus-wide without any path.** `hylla_search`, `hylla_node_full`,
   `hylla_graph_nav`, `hylla_imports_find`, `hylla_god_nodes`, `hylla_shortest_path`,
   `hylla_graph_stats`, `hylla_concept_group` (`registry.rs:134-190`) all take scope, not paths.
   MEASUREMENT.
4. **Absence of a temporal argument means HEAD.** Design position; not re-verified here.
   INFERENCE — do not rely on it from this document.

### NEEDS A ONE-TIME HUMAN ACTION

5. **`D` (or an ancestor) must be `trusted` in `trusted_paths`, before any GDD write.** An
   `Unknown` path refuses with `trust_required` and a headless agent can NEVER self-grant
   (`gdd.rs:3694-3697`; CLI equivalent `cmd/trust.rs:12-16`). The human runs
   `hylla trust add <D>` (`cmd/trust.rs:52-61`) or clicks the FE dialog's "Trust folder"
   (`gate.ts:109-117`). MEASUREMENT.
   - Caveat: the stored path is `fs::canonicalize`d by the gate at check time
     (`gdd.rs:3653`) but the store itself is LEXICAL (`trust.rs:845-867`) — so consent recorded
     via a symlinked path may not match the canonicalized query. MEASUREMENT of the two rules;
     the mismatch is INFERENCE.
6. **`D`'s content must have been INGESTED, under an artifact id the human chose.** Ingest takes
   `--artifact-id`/`--branch` as independent arguments (`cmd/ingest.rs:149-152`,
   `tools/ingest.rs:307-312`). Nothing derives them. MEASUREMENT.
7. **The agent must be TOLD its `(artifact_id, branch)`.** There is no supported query mapping `D`
   to them (§3.4). In practice this is a value pinned into the agent's brief, its lagom policy, or
   its MCP config. MEASUREMENT of the surface inventory; the "in practice" is INFERENCE.
8. **For a CODE-language GDD write, an LSP server must be registered.** The write gate refuses
   `lsp-unavailable` on code-class targets with no configured server; doc-class files are exempt
   (`crates/hylla-mcp/src/registry.rs:334`, gate documented `gdd.rs:3701-3709`). The human runs
   `hylla lsp ...` (`cmd/mod.rs:87`). MEASUREMENT.
9. **A models/embedding declaration must exist.** Hylla ships no default embedding route, so an
   ingest with no declaration is refused before publication. Not independently re-derived in this
   pass — treat as INFERENCE and verify before relying on it.

### NOT BUILT

10. **`D → (artifact_id, branch)` lookup.** Nothing on any product surface answers it. The nearest
    thing is `trust_binding`, which is Rust-only, trusted-root-only, populated only after a GDD
    write or an explicit bind, and branch-free (§3.4). **Single-lens absence claim; §12 bar not
    met.**
11. **Binding a trusted root to an artifact from a product surface.** `trust_bind` exists in Rust
    (`trust.rs:351-373`) with no CLI action (`cmd/trust.rs:43-73` has only list/add/revoke/repair),
    no Tauri command, no devserver route, no MCP tool. So the ONLY way a binding appears in normal
    use is TOFU on the first GDD write. MEASUREMENT.
12. **Reaching the trust popup from the desktop app.** The dialog is built and mounts inside
    `GraphPage` (`GraphPage.tsx:121`), but nothing in the shipped app opens `graph.html` — one
    declared window (`tauri.conf.json:14-26`) and one runtime window builder, for settings
    (`lib.rs:58`). Consent from the desktop UI is therefore unreachable; `hylla trust add` is the
    working route. INFERENCE from two measurements.
13. **Any GDD surface in the app.** The app does not depend on `hylla-mcp` or `hylla-gdd`
    (`app/src-tauri/Cargo.toml:65-71`) and registers no GDD command (`lib.rs:247-352`). An agent's
    edit leg is MCP, full stop. MEASUREMENT.
14. **Terminal-inside-Hylla joining terax's authorized cwd to Hylla's trust + artifact.** Terax's
    `workspace_authorize`/`workspace_current_dir` (`lib.rs:313-314`) and Hylla's `trusted_paths`
    are independent stores over the same directories, with no code path between them. MEASUREMENT
    of both; the "no path between them" is a single-lens absence claim.

### The shape of the gap, stated plainly

INFERENCE. A terminal agent at `D` today needs THREE facts that live in three different places and
are joined by nothing: terax's authorization of `D` as a cwd, Hylla's trust decision for `D`, and
the `(artifact_id, branch)` under which `D` was ingested. The third has no lookup at all. A
terminal-inside-Hylla dogfood loop that reuses terax maximally would most cheaply close this by
making a SPACE carry the artifact pair alongside its root — the space already owns name, root, env
and color, and Hylla already stores a per-root artifact binding on the trusted path. Those two
stores are the natural join point; nothing today joins them.
