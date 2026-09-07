# TERAX_SPACES_MAP

Read-only map of what the terax fork in `app/` already ships around "spaces", "workspace" and cwd.
Every claim below is byte-derived from HEAD. `app/TERAX.md` was treated as a hypothesis, not
evidence; where it disagrees with the bytes, the bytes are recorded and the divergence named.

Convention: **M** = measured (read from the file at that line). **I** = inference drawn from the
measurements immediately above it.

---

## 1. `spaces` — exists, wired, reachable

**M** Module is present and complete: `app/src/modules/spaces/` holds `SpaceSwitcher.tsx`,
`SpaceAvatar.tsx`, `components/InlineRename.tsx`, and `lib/{store,useSpaces,useSpacesBoot,
useSpacePersistence,serialize,activeSpace,spaceColor}.ts` plus three colocated test files
(`activeSpace.test.ts`, `serialize.test.ts`, and one more under `lib/`).

**M** Barrel `app/src/modules/spaces/index.ts:1-6` exports `SpaceMeta`, `useSpacePersistence`,
`useSpaces`, `useSpacesBoot`, `SpaceAvatar`, `SpaceSwitcher`.

**M** All four are imported and used by the running app root:
- `app/src/app/App.tsx:63-66` imports `SpaceSwitcher`, `useSpacePersistence`, `useSpaces`,
  `useSpacesBoot`.
- `App.tsx:215-224` calls `useSpacesBoot({ready, launchCwd, home, allocId, replaceTabs, markBooted,
  setActiveSpaceForNewTabs, adoptWorkspaceEnv})`.
- `App.tsx:226-231` calls `useSpacePersistence({tabs, activeId, activeSpaceId, enabled:
  spacesHydrated})`.
- `App.tsx:988-1002` builds the `spaceSwitcher` element; `App.tsx:1124` passes it to `<Header>`;
  `app/src/modules/header/Header.tsx:151` renders it inside the top bar's flex row, immediately
  left of `<TabBar>`.

**I** `spaces` survives the fork intact and is mounted on the real render path. Nothing in this
module is dead.

### Persisted shape

**M** `app/src/modules/spaces/lib/store.ts:5-19`:

```ts
export type SpaceMeta = {
  id: string;
  name: string;
  root: string | null;
  env: WorkspaceEnv;
  color?: number;      // index into SPACE_COLORS; undefined = theme primary
  createdAt: number;
  updatedAt: number;
};
export type SpaceState = { tabs: SerializedTab[]; activeTabIndex: number };
```

**M** `WorkspaceEnv` is `{kind:"local"} | {kind:"wsl"; distro:string}`
(`app/src/modules/workspace/env.ts:5`).

**M** `SerializedTab` is a tagged union of `terminal | editor | preview | markdown`
(`spaces/lib/serialize.ts:18-27`). A terminal tab serializes a recursive pane `tree` whose leaves
carry an optional `cwd` (`serialize.ts:14-16`, `:42-55`). Private terminal tabs are excluded
(`serialize.ts:57-68`).

### Where it is stored

**M** `store.ts:21-27` — one `LazyStore("terax-spaces.json", {defaults:{}, autoSave:500})`.
Keys: `"spaces"` (the `SpaceMeta[]`), `"activeId"` (string|null), and one `"state:<spaceId>"` per
space holding that space's `SpaceState`.

**M** `app/src-tauri/src/lib.rs:199` registers `tauri_plugin_store`. Bundle identifier is
`app.crynta.terax` (`app/src-tauri/tauri.conf.json:5`).

**I** The file resolves under the Tauri app-config dir for `app.crynta.terax`. It is **not** in
Hylla's `settings.db` and not under `hylla-config`'s resolved data dir — spaces persistence is a
completely separate store from every Hylla persistence surface.

### Is `root` an absolute path, and is it validated?

**M** `root` is populated in exactly two places:
- `App.tsx:923-934` `handleNewSpace` — `root: activeCwd ?? home ?? null`, where `activeCwd` is the
  active terminal leaf's cwd (`App.tsx:921`).
- `spaces/lib/useSpacesBoot.ts:58,64-73` first-run default space — `root: launchCwd ?? home ?? null`.

**M** Both sources are absolute: `home` comes from the OS home dir and `launchCwd` from
`workspace_current_dir` / `get_launch_dir`, which return canonicalized paths
(`app/src-tauri/src/modules/workspace.rs:155-161`); terminal cwd arrives from OSC 7.

**M** There is **no existence check anywhere**. `useSpaces.create` (`useSpaces.ts:50-68`) stores
`input.root` verbatim. `useSpacesBoot` never `stat`s it. `root` is never passed to
`workspace_authorize`.

**M** `root` is READ at exactly two sites, both in `App.tsx`:
- `:940-943` — after deleting a space, as the fallback cwd for the surviving space's tabs.
- `:967-975` — `handleNewTabInSpace(spaceId)`, i.e. "new tab" from a row in the space switcher
  popover.

**I** `root` is a weak, unvalidated hint used only for those two "open a tab here" moments. It is
**not** the explorer root, **not** consulted at restore, and **not** a confinement boundary.

### App restart behaviour

**M** `useSpacesBoot.ts:49-123`, single-shot guarded by `done.current`:
1. `loadAll()` reads spaces + activeId + all per-space states (`:55`).
2. Empty store → mint one `SpaceMeta{id: DEFAULT_SPACE_ID, name:"Default", root: launchCwd ?? home,
   env: prefs.defaultWorkspaceEnv}`, persist, hydrate, return (`:57-79`).
3. Otherwise, for every space, `hydrateTabs(st.tabs, space.id, allocId)` (`:81-86`).
4. Resolve the active space, `setActiveSpaceForNewTabs(active)` (`:88-92`).
5. `adoptWorkspaceEnv(activeSpaceEnv(spaces, active))` — env applied **before** any spawn (`:96-97`).
6. If the active space restored zero tabs, push one fresh terminal at
   `freshTabCwd(env, restoredHome, launchCwd, home)` (`:99-103`).
7. `Promise.allSettled(uniqueCwds(restored).map(native.workspaceAuthorize))` — every restored leaf
   cwd is authorized before tabs are installed (`:105-107`).
8. `replaceTabs(restored, activeTab.id)` (`:114-117`).

**M** Restored terminal tabs are marked `cold: true` and carry the per-leaf `cwd` that was
serialized (`serialize.ts:151-167`). `space.root` does not appear in this path.

**I** Tabs are restored into **their own last-known cwd**, not into the space's root. If a leaf's
saved cwd is gone, the PTY layer silently falls back to home
(`app/src-tauri/src/modules/workspace.rs:120-133`, which logs a warning and returns `None`).

**M** Writes: `useSpacePersistence.ts:7` 3 s debounce, plus flush on `visibilitychange` hidden,
`blur`, `beforeunload`, and unmount (`:86-101`). Writes are gated on `enabled: spacesHydrated`
(`App.tsx:230`) so restore never round-trips.

---

## 2. The workspace authorization registry

**M** `app/src-tauri/src/modules/workspace.rs:19-71` — `WorkspaceRegistry { roots:
Mutex<HashSet<PathBuf>>, canonical_cache: Mutex<HashMap<..>> }`. `authorize()` canonicalizes and
inserts (`:26-31`). `is_authorized()` is a **prefix** test: `set.iter().any(|root|
target.starts_with(root))` (`:33-36`).

**M** Bootstrapped at startup with the launch dir **and the user's entire home directory**:
`bootstrap_registry` (`:135-140`) calls `authorize(resolve_launch_dir())` then
`authorize(dirs::home_dir())`.

**M** Two commands: `workspace_authorize(path, workspace)` (`:142-152`) resolves WSL-vs-local, then
canonicalizes and registers the root; `workspace_current_dir()` (`:154-161`) authorizes and returns
the launch dir. Both registered at `app/src-tauri/src/lib.rs:313-314`.

### What it gates — and what it does NOT

**M** Three helper shapes, and the difference is load-bearing:

| helper | behaviour | line |
|---|---|---|
| `authorize_spawn_cwd` | canonicalize, require dir, **REFUSE if not under an authorized root** | `:75-96` |
| `authorize_user_spawn_cwd` | canonicalize, require dir, **REGISTER it** (never refuses on scope) | `:100-116` |
| `user_spawn_cwd_or_home` | wraps the above; on error logs a warning and returns `None` → home | `:120-133` |

**M** Call sites (`rg` over `app/src-tauri/src`, excluding `workspace.rs`):
- **git** — `git/utils.rs:59`, `git/operations.rs:26`, `git/operations.rs:88`: `is_authorized` check,
  refuse otherwise. **Gated.**
- **fs watch** — `fs/watch.rs:657`, `:1151`. **Gated.**
- **LSP spawn** — `lsp/mod.rs:82` via `authorize_spawn_cwd`. **Gated.**
- **AI/agent shell** — `shell/mod.rs:55, :179, :216, :244` via `authorize_spawn_cwd`. **Gated.**
- **PTY spawn** — `pty/mod.rs:57` via `user_spawn_cwd_or_home`. **NOT gated — it auto-registers.**

**I** *Spawning a PTY in a directory does not require prior authorization.* The user-initiated
terminal path deliberately widens the registry instead of refusing (the comment at `:98-99` says so
explicitly). Git, LSP, fs-watch and the AI tool shell are the gated consumers. So the registry is an
**AI/automation containment boundary**, not a user containment boundary.

**M** Symlink escape is blocked for the gated path — `authorize_spawn_cwd` canonicalizes before the
prefix test, locked by `authorize_spawn_cwd_blocks_symlink_escape` (`workspace.rs:876-890`).

### Persistence and lifetime

**M** `WorkspaceRegistry` is a `Mutex<HashSet<PathBuf>>` in Tauri managed state. There is no
serialization anywhere in `workspace.rs`.

**I** **Per-process, in-memory only.** Every restart starts from `bootstrap_registry` (launch dir +
home) and is re-widened by `useSpacesBoot`'s `workspaceAuthorize` sweep over restored cwds
(`useSpacesBoot.ts:106`). Nothing about it is durable. This is *not* a trust store.

### Who calls it from the frontend

**M** Wrapper: `app/src/modules/ai/lib/native.ts:140-142` (`workspaceCurrentDir`,
`workspaceAuthorize`). Three callers:
- `spaces/lib/useSpacesBoot.ts:106` — at boot, for every restored terminal leaf cwd.
- `app/src/app/hooks/useWorkspaceSwitcher.ts:48, :68` — when switching Local↔WSL, for the new
  normalized root and the new home.
- `app/src/app/App.tsx:844` — fire-and-forget, `.catch(() => {})`.

**M** Plus `app/src/lib/launchDir.ts:5-10`, which invokes `workspace_current_dir` as a fallback
after `get_launch_dir`.

**I** No UI affordance calls `workspace_authorize`. There is no "open folder / trust this folder"
user action in terax; authorization happens implicitly as a side effect of restore, workspace
switching, and PTY spawn.

---

## 3. cwd flow for a new terminal tab

**M** `App.tsx:495-497` — `openNewTab` = `newTab(inheritedCwdForNewTab())`. Same for private
(`:499-501`) and block (`:503-505`) tabs. `openNewTab` is bound to the `tab.new` shortcut
(`:658`), the command palette (`:1013`), and the header `+` (`:1109`).

**M** `app/src/modules/tabs/lib/useWorkspaceCwd.ts:30-36` — `inheritedCwdForNewTab`:
1. active tab is a terminal with a cwd → that cwd;
2. else `lastTerminalCwd.current` (a ref updated whenever a terminal tab with a cwd becomes active,
   `:16-20`);
3. else `home`;
4. else `undefined`.

**M** `explorerRoot` is a separate derivation (`:22-28`): active terminal cwd → last terminal cwd →
first terminal tab with a cwd → `home`.

**M** With no active tab and no history, the chain lands on `home`. `space.root` is **not** in
either chain.

**M** `useTabs.newTabInSpace(spaceId, cwd)` (`useTabs.ts:306-314`) is the one entry point that takes
an explicit cwd, and `App.tsx:967-975` supplies `space.root` there.

**I** Two different "new terminal" doors with different cwd rules: the ordinary one inherits from
the active tab; the space-switcher row's "new tab" uses `space.root`.

### Is the shell confined?

**M** `pty/mod.rs:57` → `user_spawn_cwd_or_home`, which *registers* the cwd rather than refusing it
(`workspace.rs:100-116`). The child is a real login shell.

**I** **No.** The cwd argument only sets the shell's starting directory. `cd /anywhere` works
normally, and OSC 7 will report the new cwd back, which then propagates into `tab.cwd`,
`explorerRoot`, and the next inherited cwd. Nothing narrows the process. Confining the shell would
require an OS sandbox, which terax does not have.

---

## 4. The left panel today

**M** `app/src/modules/sidebar/types.ts:1` — `export type SidebarViewId = "explorer" |
"source-control";` **Two views. That is the whole enum.**

**M** `SidebarRail.tsx:22-30` — the rail renders exactly two buttons: **"Files"** (`FolderTreeIcon`)
and **"Source Control"** (`FolderGitTwoIcon`, with a changed-file count badge). `SIDEBAR_RAIL_HEIGHT
= 36` (`:6`).

**M** `App.tsx:1183-1185` mounts `<SidebarRail activeView={sidebarView}
onSelectView={persistSidebarView} …/>`; `App.tsx:1155-1158` swaps the panel body on
`sidebarView === "explorer"`.

**M** The rail sits at the **bottom** of the sidebar panel — `SidebarRail.tsx:35` uses
`border-t border-border/60`, and in `App.tsx` the rail (`:1183`) renders after the panel body
(`:1155`).

**M** Sidebar geometry: default 260 px, min 220, max 480
(`useSidebarPanel.ts:11-13`). Width, selected view, and collapsed state persist in
**`localStorage`** under `terax.sidebar.width` / `.view` / `.collapsed` (`:14-16`) — a third
persistence mechanism, distinct from both the store plugin and settings.db.

**M** The space switcher is **not** in the left panel. It is a `Popover`
(`SpaceSwitcher.tsx:241`) whose trigger is a small button showing `current.name` plus a chevron
(`:243-257`), rendered in the **top header bar** at `Header.tsx:151`.

**I** What the developer sees on the left today: one resizable panel showing either the file
explorer or the source-control view, with a two-button horizontal rail pinned along its bottom
edge. **There is no project list, no space list, and no activity bar in the left panel.** The only
"which project am I in" affordance is the header pill left of the tab bar.

**Divergence from `TERAX.md`.** `TERAX.md`'s sidebar bullet says "activity bar + collapsible side
panels (explorer, source control, **git history**)". Git history is **not** a sidebar view in this
fork — `SidebarViewId` has no such variant. Git history is a tab kind instead
(`App.tsx:904-909`, `openGitGraphFromContext` at `:1018`). Treat that bullet as stale.

---

## 5. Everything that could plausibly be "the project"

**M/I** Four distinct concepts, none of which is a Hylla project:

1. **Space** (`SpaceMeta`) — the closest fit. Named, colorable, reorderable, has an optional `root`,
   owns a set of tabs, persists across restarts. **This is the real one.**
2. **Workspace env** (`WorkspaceEnv`) — Local vs a WSL distro. An *execution environment selector*,
   not a location. On non-Windows it is always `{kind:"local"}` and `resolve_path` is the identity
   function (`workspace.rs:346-349`). Confusingly named; unrelated to "workspace" in the VS Code
   sense.
3. **Authorized root** (`WorkspaceRegistry.roots`) — an in-memory set of directory prefixes that
   gate git/LSP/fs-watch/AI-shell. Unnamed, unlabelled, invisible in the UI, not persisted.
4. **Explorer root / tab cwd** — derived per-render from the active terminal's cwd
   (`useWorkspaceCwd.ts:22-28`). Ephemeral and follows the shell.

---

## 6. NOUN LIST — what each word actually means in this code

| noun | code identity | what it actually means |
|---|---|---|
| **space** | `SpaceMeta` (`spaces/lib/store.ts:5-14`) | A named, colored, ordered container for a set of tabs, with an optional unvalidated `root` and a `WorkspaceEnv`. The only user-visible "project-like" grouping. Persisted in `terax-spaces.json`. |
| **space root** | `SpaceMeta.root: string \| null` | An absolute path *hint*, read at only two sites (`App.tsx:942`, `:971`). Never validated, never authorized, never used at restore. Not a boundary. |
| **space state** | `SpaceState` (`store.ts:16-19`) | `{tabs: SerializedTab[], activeTabIndex}` under key `state:<spaceId>`. The per-space tab persistence. |
| **workspace** (noun, terax) | `WorkspaceEnv` (`workspace/env.ts:5`) | Local vs WSL distro. An **environment**, not a directory. On macOS/Linux it is always Local. |
| **workspace** (registry) | `WorkspaceRegistry` (`workspace.rs:20`) | In-memory set of authorized directory prefixes. Gates git/LSP/fs-watch/AI-shell. Not persisted, no UI. |
| **authorized root** | an entry in `WorkspaceRegistry.roots` | A canonical directory prefix. Home is authorized at boot (`workspace.rs:137-139`), so most of the user's tree is already in scope. |
| **project** | *(does not exist)* | No type, no symbol, no store key. The word is unclaimed in terax code. |
| **root** (explorer) | `explorerRoot` (`useWorkspaceCwd.ts:22-28`) | Derived per-render from the active terminal's cwd; falls back to `home`. Ephemeral. |
| **cwd** (tab) | `TerminalTab.cwd` / pane-leaf `cwd` | Live shell cwd reported over OSC 7. Serialized per leaf; drives explorer root and new-tab inheritance. |
| **launch cwd** | `LAUNCH_CWD` (`workspace.rs:165-183`) | Snapshotted once at startup so later `chdir` cannot shift it. Feeds the first space's root and `workspace_current_dir`. |
| **distro** | `WslDistro` (`workspace.rs:331-336`) | A WSL distribution name. Windows-only; validated against traversal (`is_safe_distro_name`, `:356-366`). |
| **tab** | `Tab` union (`useTabs.ts`) | `terminal \| editor \| preview \| markdown \| ai-diff \| git-diff \| git-history \| git-commit-file`. Every tab carries a `spaceId`. Only the first four serialize. |
| **pane / leaf** | `PaneNode` (`terminal/lib/panes.ts`) | Split tree inside one terminal tab. Each leaf is one PTY and carries its own `cwd`. |
| **sidebar view** | `SidebarViewId` (`sidebar/types.ts:1`) | `"explorer" \| "source-control"`. Exactly two. |
| **trust** (Hylla) | `hylla_trust_check/set/list` (`app/src-tauri/src/trust.rs:163,190,221`) | Hylla's own trusted-path surface, already registered at `lib.rs:338-340`. **Terax knows nothing about it.** |

**I** The naming recommendation that falls out: `space` is free of collisions and already means
"the user's named working context". `workspace` is **taken twice** in terax with two different
meanings (env selector, auth registry) and should not be reused. `project` is entirely unclaimed
and is available if a fresh word is wanted.

---

## 7. Wired vs vestigial

**Wired and reachable:**
- Whole `spaces` module — boot, persistence, switcher popover, command-palette entries
  (`App.tsx:1030-1034`).
- `workspace_authorize` / `workspace_current_dir` — registered (`lib.rs:313-314`) and called from
  three FE sites.
- The gated consumers: git, LSP, fs-watch, AI shell.
- Sidebar rail, two views, localStorage geometry.

**Present but effectively inert:**
- **`SpaceMeta.root`** — written on create, read at two sites only, never validated, absent from
  the restore path. It is the field a Hylla artifact binding would most naturally hang off, and it
  is currently doing almost no work.
- **`SpaceMeta.color`** — optional accent only.
- **WSL half of `WorkspaceEnv`** — `#[cfg(windows)]` throughout `workspace.rs`; `resolve_path` is
  the identity on this platform (`:346-349`), `wsl_list_distros` returns `Ok(vec![])` (`:543-546`).
  Dead on the developer's machine.
- **`App.tsx:844`'s `workspaceAuthorize(cwd).catch(() => {})`** — failures are swallowed silently.

**Stale in `TERAX.md`:** the sidebar bullet lists a `git-history` side panel that does not exist as
a `SidebarViewId`.

**Not verified (stated, not proven):** I did not run the app, Playwright, or any Rust test. Every
claim here is static. The `terax-spaces.json` on-disk location is an inference from the plugin
registration plus the bundle identifier, not a file I read.

---

## MINIMUM DELTA

**To let a space also carry a Hylla artifact binding and trust state: almost nothing.**

**1. `SpaceMeta` — two optional fields, no migration.** `SpaceMeta` is a plain serde-free TS type
persisted as JSON through `tauri-plugin-store` (`store.ts:5-14`). `loadAll` casts whatever it finds
(`store.ts:41`, `v as SpaceMeta[]`) with **no schema validation and no version field**, so adding
optional fields is backward- and forward-compatible by construction: old rows read back with the
new fields `undefined`, and an older build reading a newer file ignores them. Adding e.g.
`artifactId?: string; branch?: string;` costs **zero migration code and zero changes to
`useSpacesBoot`**.

**2. Trust state — do NOT add a field.** Hylla already owns the trust store, and it is already
wired into this exact binary: `hylla_trust_check`, `hylla_trust_set`, `hylla_trust_list`
(`app/src-tauri/src/trust.rs:163, :190, :221`) are registered in the same `invoke_handler` as the
terax commands (`app/src-tauri/src/lib.rs:338-340`), backed by `hylla-settings`' `trusted_paths`.
Duplicating trust into `terax-spaces.json` would create a rival source of truth over an
already-persisted one. **The delta is a read, not a field:** call `hylla_trust_check(space.root)`
where the UI needs the badge. Nothing in `spaces/` has to change to make that possible.

**3. Mutator plumbing — one method, mechanically identical to three that exist.**
`useSpaces` already ships `rename`, `setEnv`, `setColor` (`useSpaces.ts:70-92`), each a five-line
`map` + `set` + `void saveSpacesList(spaces)`. A `setArtifact(id, binding)` is a copy of `setColor`
(`:86-92`). **This is the only genuinely new code required**, and it is under ten lines.

**4. UI surface — already exists.** `SpaceSwitcher`'s `SpaceRow` already renders per-space controls
(rename, delete, new tab, expand) and already receives the full `SpaceMeta`
(`SpaceSwitcher.tsx:267-300`). An artifact/trust indicator is a new child in an existing row, not a
new surface. **No new panel, no new route, no new store.**

**5. Left-panel "project" view — this is the one real gap.** There is currently no left-panel
project surface at all: `SidebarViewId` is two variants (`sidebar/types.ts:1`) and the space
switcher lives in the header. Adding a third rail entry means one variant in that union, one item
in `SidebarRail.tsx:22-30`, one branch in `App.tsx:1155-1158`, and one string in
`readSidebarView`'s allowlist (`useSidebarPanel.ts:40`, which hard-codes the two literals). Four
small edits, all additive, all in existing switch points. **The persistence, collapse, resize,
focus and keyboard plumbing come free.**

**Things that would be a mistake, stated plainly:**

- **Do not repurpose `WorkspaceRegistry` as trust.** It authorizes the entire home directory at boot
  (`workspace.rs:137-139`), it is prefix-matched, it is in-memory only, and the PTY path *widens* it
  on every user spawn (`:100-116`). It is an AI-automation containment boundary and would be a false
  trust signal.
- **Do not make `space.root` load-bearing without validating it first.** Nothing today checks it
  exists. If an artifact binding hangs off it, that absent check becomes a real defect rather than a
  harmless one.
- **Do not add a second "workspace" meaning.** The word already carries two in this codebase.
