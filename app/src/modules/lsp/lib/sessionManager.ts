import { usePreferencesStore } from "@/modules/settings/preferences";
import { currentWorkspaceEnv } from "@/modules/workspace";
import type { Extension } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import type { HyllaLspClient } from "./client";
import { detectBinary } from "./detect";
import { getLspNavigator } from "./navigator";
import { type LspPreset, serverForLanguage } from "./presets";
import { type Unserved, useLspRuntimeStore } from "./runtimeStore";
import type { TauriLspTransport } from "./transport";
import { fileUriToPath, pathToFileUri } from "./uri";

const IDLE_SHUTDOWN_MS = 3 * 60 * 1000;
const CRASH_WINDOW_MS = 5 * 60 * 1000;
const MAX_CRASHES = 3;
const SHUTDOWN_TIMEOUT_MS = 2000;
const MAX_SESSIONS_PER_PRESET = 4;
const CRASH_COOLDOWN_MS = [2_000, 10_000, 30_000];
const EVICTION_MIN_AGE_MS = 10_000;

type Managed = {
  key: string;
  preset: LspPreset;
  root: string;
  client: HyllaLspClient;
  transport: TauriLspTransport;
  /** The desktop's id for the server, kept past `transport.close()`. */
  serverId: number | null;
  refs: Map<string, number>;
  idleTimer: ReturnType<typeof setTimeout> | null;
  closing: boolean;
  bornAt: number;
};

export type LspDocHandle = {
  extension: Extension;
  release: () => void;
};

const sessions = new Map<string, Managed>();
/** Sessions starting, each settling to the session or why it did not start. */
const creating = new Map<string, Promise<Managed | Unserved>>();
const crashTimes = new Map<string, number[]>();

/**
 * The desktop ids of the servers this page started and has not stopped. A
 * reload ends the page but not its servers: each goes on answering into a
 * callback the new page never had, and runs until Hylla quits. The record
 * outlives the page (it is the window's session storage), so the page that
 * replaces it stops them.
 */
const STARTED_KEY = "hylla.lsp.started";

function startedIds(): number[] {
  try {
    const ids: unknown = JSON.parse(
      sessionStorage.getItem(STARTED_KEY) ?? "[]",
    );
    return Array.isArray(ids)
      ? ids.filter((id): id is number => typeof id === "number")
      : [];
  } catch (e) {
    console.warn("[lsp] cannot read which servers this window started", e);
    return [];
  }
}

function recordStarted(ids: number[]): void {
  try {
    sessionStorage.setItem(STARTED_KEY, JSON.stringify(ids));
  } catch (e) {
    console.warn(
      "[lsp] cannot record which servers this window started; a reload will leave them running",
      e,
    );
  }
}

function started(id: number): void {
  recordStarted([...startedIds(), id]);
}

function stopped(id: number | null): void {
  if (id === null) return;
  recordStarted(startedIds().filter((x) => x !== id));
}

/** Stops the servers the page before this one left running. */
async function stopLeftovers(): Promise<void> {
  const left = startedIds();
  if (left.length === 0) return;
  recordStarted([]);
  await Promise.all(
    left.map((id) =>
      invoke("lsp_kill", { id }).catch((e: unknown) =>
        console.warn(`[lsp] could not stop server ${id} left by a reload`, e),
      ),
    ),
  );
}

/** Settles once the servers a reload left behind are stopped. */
export const reaped: Promise<void> = stopLeftovers();

// The page asks its servers to stop as it goes; a request the closing page
// cannot finish is caught by `reaped` in the page after it.
if (typeof window !== "undefined") {
  window.addEventListener("pagehide", (e) => {
    if ((e as PageTransitionEvent).persisted) return;
    for (const managed of sessions.values()) managed.transport.close();
  });
}

function basename(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

function crashedOut(key: string): boolean {
  const now = Date.now();
  const times = (crashTimes.get(key) ?? []).filter(
    (t) => now - t < CRASH_WINDOW_MS,
  );
  crashTimes.set(key, times);
  return times.length >= MAX_CRASHES;
}

function recordCrash(key: string): void {
  const times = crashTimes.get(key) ?? [];
  times.push(Date.now());
  crashTimes.set(key, times);
}

/**
 * The file at `path` gets no language server, and `why` says so: in the
 * console, and to the status bar's pill, which shows it while the file is
 * open with its server turned on.
 */
function unserved(path: string, why: string, details?: string): null {
  console.warn(
    `[lsp] no language server for ${path}: ${why}${details ? ` (${details})` : ""}`,
  );
  useLspRuntimeStore.getState().setUnserved(path, why, details);
  return null;
}

/**
 * The desktop's refusal of a folder Hylla has not been given yet. Its only
 * form is these words, so they are matched here and nowhere else.
 */
const FOLDER_NOT_OPEN = "cwd is outside the authorized workspace";

/**
 * Why a server did not start, in words a person can act on. A folder that is
 * not open yet cannot be fixed by Restart alone, so it names the step that
 * works first.
 */
function startFailure(
  preset: LspPreset,
  root: string,
  raw: string,
): { title: string; description: string; unserved: Unserved } {
  if (raw.startsWith(FOLDER_NOT_OPEN)) {
    const step = `Open a terminal in that folder, then press Restart.`;
    return {
      title: `Can't start the ${preset.name} language server`,
      description: `Its project folder isn't open: ${root}. ${step}`,
      unserved: {
        why: `Hylla can't start the ${preset.name} language server for this file because its project folder isn't open: ${root}. ${step}`,
        details: raw,
      },
    };
  }
  return {
    title: `${preset.name} language server failed to start`,
    description: raw,
    unserved: {
      why: `Hylla could not start the ${preset.name} language server in ${root}. Press Restart to try again.`,
      details: raw,
    },
  };
}

/**
 * The language server's extension for the file at `path`, or null with the
 * reason recorded where the status bar reads it (`unserved`).
 */
export async function acquireDocExtension(
  path: string,
  langId: string,
): Promise<LspDocHandle | null> {
  if (currentWorkspaceEnv().kind !== "local") {
    return unserved(
      path,
      "Language servers run only on this computer, not in WSL.",
    );
  }
  const prefs = usePreferencesStore.getState();
  const preset = serverForLanguage(
    langId,
    prefs.lspCustomServers,
    prefs.lspActivation,
  );
  if (!preset) {
    return unserved(path, `No language server is set up for ${langId} files.`);
  }
  if (prefs.lspActivation[preset.id] !== "enabled") {
    return unserved(
      path,
      `The ${preset.name} language server is not turned on.`,
    );
  }
  if (!(await detectBinary(preset.command))) {
    return unserved(path, `Hylla found no ${preset.command} on your PATH.`);
  }

  // No project root means no session: a per-directory fallback multiplied
  // servers per open file and burned gigabytes.
  const markers = preset.rootMarkers.length > 0 ? preset.rootMarkers : [".git"];
  let root: string | null;
  try {
    root = await invoke<string | null>("lsp_resolve_root", { path, markers });
  } catch (e) {
    return unserved(
      path,
      `Hylla could not look for this file's project folder: ${String(e)}`,
    );
  }
  if (!root) {
    return unserved(
      path,
      `No project folder found. ${preset.name} needs one of ${markers.join(", ")} in a folder above this file, below your home folder.`,
    );
  }
  const key = `${preset.id}\u0000${root}`;
  if (crashedOut(key)) {
    return unserved(
      path,
      `The ${preset.name} language server crashed ${MAX_CRASHES} times in five minutes in ${root}, so Hylla stopped starting it there. Restart tries again.`,
    );
  }
  if (
    !sessions.has(key) &&
    [...sessions.values()].filter((m) => m.preset.id === preset.id).length >=
      MAX_SESSIONS_PER_PRESET
  ) {
    return unserved(
      path,
      `${preset.name} already runs for ${MAX_SESSIONS_PER_PRESET} projects, the most at once. Close the files of another project, then press Restart.`,
    );
  }

  // Evict idle sessions of other roots; the age guard keeps simultaneous
  // multi-root opens from evicting each other's newborn sessions.
  if (!sessions.has(key)) {
    const now = Date.now();
    for (const m of sessions.values()) {
      if (
        m.preset.id === preset.id &&
        m.refs.size === 0 &&
        !m.closing &&
        now - m.bornAt > EVICTION_MIN_AGE_MS
      ) {
        void closeSession(m);
      }
    }
  }

  const managed =
    sessions.get(key) ?? (await getOrCreateSession(key, preset, root));
  if ("why" in managed) return unserved(path, managed.why, managed.details);

  const uri = pathToFileUri(path);
  const languageId = preset.languages[langId] ?? langId;
  const mod = await import("./client");
  const extension: Extension = [
    mod.lspInteractions({
      client: managed.client,
      documentUri: uri,
      rootPath: managed.root.replace(/\\/g, "/"),
      onExternal: (extUri, line) => {
        const target = fileUriToPath(extUri);
        if (target) getLspNavigator()?.openFile(target, line);
      },
    }),
    mod.languageServerWithTransport({
      client: managed.client,
      transport: managed.transport,
      rootUri: pathToFileUri(managed.root),
      workspaceFolders: [
        { uri: pathToFileUri(managed.root), name: basename(managed.root) },
      ],
      documentUri: uri,
      languageId,
      allowHTMLContent: false,
      synchronizationMethod: mod.SynchronizationMethod.Incremental,
    }) as Extension,
    mod.pullDiagnostics({ client: managed.client, documentUri: uri }),
  ];

  addRef(managed, uri);
  useLspRuntimeStore.getState().clearUnserved(path);
  let released = false;
  return {
    extension,
    release: () => {
      if (released) return;
      released = true;
      releaseRef(managed, uri);
    },
  };
}

function getOrCreateSession(
  key: string,
  preset: LspPreset,
  root: string,
): Promise<Managed | Unserved> {
  let inflight = creating.get(key);
  if (!inflight) {
    inflight = createSession(key, preset, root).finally(() =>
      creating.delete(key),
    );
    creating.set(key, inflight);
  }
  return inflight;
}

async function createSession(
  key: string,
  preset: LspPreset,
  root: string,
): Promise<Managed | Unserved> {
  const existing = sessions.get(key);
  if (existing) return existing;

  const store = useLspRuntimeStore.getState();
  store.upsertSession({ key, presetId: preset.id, root, status: "starting" });

  const [{ TauriLspTransport }, { HyllaLspClient }] = await Promise.all([
    import("./transport"),
    import("./client"),
  ]);

  if (HyllaLspClient.hostPid === null) {
    HyllaLspClient.hostPid = await invoke<number>("lsp_host_pid").catch(
      () => null,
    );
  }

  const transport = new TauriLspTransport();
  try {
    await transport.start({
      command: preset.command,
      args: preset.args,
      root,
      env: preset.env,
      maxMemoryMb: preset.maxMemoryMb,
    });
  } catch (e) {
    // Never a crash, and never retried by itself: a server the desktop
    // refused never ran, so the crash budget would lock the folder out and a
    // retry would meet the same refusal. Restart asks again.
    store.removeSessionQuiet(key);
    const failure = startFailure(preset, root, String(e));
    toast.error(failure.title, { description: failure.description });
    return failure.unserved;
  }
  const serverId = transport.id;
  if (serverId !== null) started(serverId);

  const rootUri = pathToFileUri(root);
  const client = new HyllaLspClient({
    transport,
    rootUri,
    workspaceFolders: [{ uri: rootUri, name: basename(root) }],
    documentUri: rootUri,
    languageId: "",
    initializationOptions: preset.initializationOptions,
    onClose: () => handleServerExit(key),
    onError: (e) => console.error(`[lsp:${preset.id}]`, e),
  });

  const managed: Managed = {
    key,
    preset,
    root,
    client,
    transport,
    serverId,
    refs: new Map(),
    idleTimer: null,
    closing: false,
    bornAt: Date.now(),
  };
  sessions.set(key, managed);
  // Exit can beat the map insert when the binary dies instantly (e.g. a
  // rustup proxy for an uninstalled component); reap it here.
  if (transport.exitInfo) {
    handleServerExit(key);
    const said =
      transport.exitInfo.reason ?? transport.exitInfo.stderrTail.slice(-300);
    return {
      why: `The ${preset.name} language server stopped as it started. Press Restart to try again.`,
      ...(said ? { details: said } : {}),
    };
  }

  void client.initializePromise.then(() => {
    if (sessions.get(key) === managed) {
      const runtime = useLspRuntimeStore.getState();
      runtime.clearFailed(preset.id);
      runtime.upsertSession({
        key,
        presetId: preset.id,
        root,
        status: "running",
      });
    }
  });

  return managed;
}

function handleServerExit(key: string): void {
  const managed = sessions.get(key);
  if (!managed || managed.closing) return;
  managed.closing = true;
  if (managed.idleTimer) clearTimeout(managed.idleTimer);
  recordCrash(key);
  sessions.delete(key);
  stopped(managed.serverId);
  managed.client.close();
  useLspRuntimeStore.getState().removeSessionQuiet(key);
  const info = managed.transport.exitInfo;
  // Budget kills don't respawn: reloading would repay the startup peak
  // that got the server killed. Restart from the pill is explicit.
  if (info?.reason) {
    crashTimes.set(
      key,
      Array.from({ length: MAX_CRASHES }, () => Date.now()),
    );
    useLspRuntimeStore.getState().setFailed(managed.preset.id, info.reason);
    toast.error(`${managed.preset.name} language server stopped`, {
      description: info.reason,
    });
    return;
  }
  const tail = info?.stderrTail;
  if (crashedOut(key)) {
    useLspRuntimeStore
      .getState()
      .setFailed(
        managed.preset.id,
        tail ? tail.slice(-300) : "The server kept crashing.",
      );
    toast.error(`${managed.preset.name} language server keeps crashing`, {
      description: tail ? tail.slice(-300) : "Giving up for this workspace.",
    });
    return;
  }
  if (tail) {
    toast.error(`${managed.preset.name} language server exited`, {
      description: tail.slice(-300),
    });
  }
  // Delay the re-acquire trigger so an OOM-killed server doesn't respawn
  // into an instant second memory spike.
  const crashes = crashTimes.get(key)?.length ?? 1;
  const delay =
    CRASH_COOLDOWN_MS[Math.min(crashes - 1, CRASH_COOLDOWN_MS.length - 1)];
  setTimeout(
    () => useLspRuntimeStore.getState().bumpGeneration(managed.preset.id),
    delay,
  );
}

function addRef(managed: Managed, uri: string): void {
  if (managed.idleTimer) {
    clearTimeout(managed.idleTimer);
    managed.idleTimer = null;
  }
  managed.refs.set(uri, (managed.refs.get(uri) ?? 0) + 1);
}

function releaseRef(managed: Managed, uri: string): void {
  const count = managed.refs.get(uri);
  if (count === undefined) return;
  if (count > 1) {
    managed.refs.set(uri, count - 1);
    return;
  }
  managed.refs.delete(uri);
  if (!managed.closing) managed.client.textDocumentDidClose(uri);
  if (managed.refs.size === 0 && !managed.closing) {
    managed.idleTimer = setTimeout(() => {
      void closeSession(managed);
    }, IDLE_SHUTDOWN_MS);
  }
}

async function closeSession(managed: Managed): Promise<void> {
  if (managed.closing) return;
  managed.closing = true;
  if (managed.idleTimer) {
    clearTimeout(managed.idleTimer);
    managed.idleTimer = null;
  }
  sessions.delete(managed.key);
  useLspRuntimeStore.getState().removeSession(managed.key, managed.preset.id);
  await managed.client.shutdownGracefully(SHUTDOWN_TIMEOUT_MS);
  managed.transport.close();
  stopped(managed.serverId);
}

export function notifyDocumentSaved(path: string): void {
  const uri = pathToFileUri(path);
  for (const managed of sessions.values()) {
    if (managed.refs.has(uri) && !managed.closing) {
      managed.client.textDocumentDidSave(uri);
    }
  }
}

export async function stopPresetSessions(presetId: string): Promise<void> {
  const targets = [...sessions.values()].filter(
    (m) => m.preset.id === presetId,
  );
  await Promise.all(targets.map((m) => closeSession(m)));
  for (const key of crashTimes.keys()) {
    if (key.startsWith(`${presetId}\u0000`)) crashTimes.delete(key);
  }
}

export async function lspFormatDocument(
  view: EditorView,
): Promise<"done" | "unsupported"> {
  if (sessions.size === 0) return "unsupported";
  const { formatDocumentAndWait } = await import("./client");
  return formatDocumentAndWait(view);
}

// Open docs re-acquire automatically via the generation bump, so a stop
// while still enabled is a restart.
export async function restartPresetSessions(presetId: string): Promise<void> {
  await stopPresetSessions(presetId);
  const store = useLspRuntimeStore.getState();
  store.clearFailed(presetId);
  store.bumpGeneration(presetId);
}

// Disabling can happen in the Settings window; sessions live here. React to
// the mirrored preference change instead of a direct call.
usePreferencesStore.subscribe((state, prev) => {
  if (state.lspActivation === prev.lspActivation) return;
  for (const managed of sessions.values()) {
    if (state.lspActivation[managed.preset.id] !== "enabled") {
      void stopPresetSessions(managed.preset.id);
    }
  }
});
