// @vitest-environment jsdom

import {
  acquireDocExtension,
  type LspDocHandle,
} from "@/modules/lsp/lib/sessionManager";
import { fileUriToPath } from "@/modules/lsp/lib/uri";
import type { AutoSaveMode } from "@/modules/settings/autoSaveMode";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useWorkspaceEnvStore, type WorkspaceEnv } from "@/modules/workspace";
import { act, renderHook } from "@testing-library/react";
import { toast } from "sonner";
import {
  afterAll,
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  type MockInstance,
  vi,
} from "vitest";
import { createSingleFlightSave } from "./autoSave";
import { saveActiveEditor } from "./saveShortcut";
import { useDocument } from "./useDocument";

// The document hook runs for real in React, with the real settings store,
// workspace store and language-server sessions. Only the desktop answers,
// through Tauri's own IPC mock: its file commands go to `desktop`, which each
// test scripts, and its language-server commands to one server that answers
// `initialize` and records every message the app sends it. Installed once,
// before any module loads: a session's message channel is a callback the
// mock holds, and reinstalling the mock would drop it.
const boundary = await vi.hoisted(async () => {
  const state = {
    desktop: (_cmd: string, _args: Record<string, unknown>): unknown => {
      throw new Error("no desktop scripted");
    },
    /** Every message the app sent the language server, parsed. */
    lspSent: [] as { id?: number; method?: string; params?: unknown }[],
    /** The callback the server's messages to the app are delivered to. */
    lspChannel: 0,
  };
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  let replies = 0;
  mocks.mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      if (cmd.startsWith("fs_")) return state.desktop(cmd, args);
      switch (cmd) {
        case "lsp_detect":
          return "/usr/local/bin/rust-analyzer";
        case "lsp_resolve_root":
          return "/";
        case "lsp_host_pid":
          return 1;
        case "lsp_spawn": {
          state.lspChannel = (args.onMessage as { id: number }).id;
          return 7;
        }
        case "lsp_send": {
          const msg = JSON.parse(String(args.message));
          state.lspSent.push(msg);
          if (msg.method === "initialize") {
            const reply = JSON.stringify({
              jsonrpc: "2.0",
              id: msg.id,
              result: { capabilities: {} },
            });
            const internals = (
              window as unknown as {
                __TAURI_INTERNALS__: {
                  runCallback: (id: number, data: unknown) => void;
                };
              }
            ).__TAURI_INTERNALS__;
            queueMicrotask(() =>
              internals.runCallback(state.lspChannel, {
                index: replies++,
                message: new TextEncoder().encode(reply).buffer,
              }),
            );
          }
          return null;
        }
        case "lsp_kill":
        case "hylla_app_store_set":
          return null;
        default:
          throw new Error(`unanswered IPC command: ${cmd}`);
      }
    },
    { shouldMockEvents: true },
  );
  return state;
});

/** The desktop's file commands, as each test scripts them. */
const desktop =
  vi.fn<(command: string, args: Record<string, unknown>) => unknown>();
boundary.desktop = (cmd, args) => desktop(cmd, args);

/** The files the language server was told were saved, in order. */
const didSaves = () =>
  boundary.lspSent
    .filter((m) => m.method === "textDocument/didSave")
    .map((m) =>
      fileUriToPath(
        (m.params as { textDocument: { uri: string } }).textDocument.uri,
      ),
    );

const DELAY = 25;

/**
 * Takes the clock that times the auto save delay, a `setTimeout`, and only
 * that one: React schedules its own work on the others, and a count of timers
 * must count the delay alone.
 */
function fakeDelay(): void {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
}

function autoSave(mode: AutoSaveMode): void {
  usePreferencesStore.setState({
    editorAutoSaveMode: mode,
    editorAutoSaveDelay: DELAY,
  });
}

function workspace(env: WorkspaceEnv): void {
  useWorkspaceEnvStore.getState().setEnv(env);
}

/** The real toasts the hook raises, watched. */
let toasts: {
  dismiss: MockInstance<typeof toast.dismiss>;
  error: MockInstance<typeof toast.error>;
  warning: MockInstance<typeof toast.warning>;
};

// A rust-analyzer session open on each file these tests save, so a save that
// tells the language server is seen, and one that must not is seen not to.
const LSP_PATHS = ["/note.txt", "/old.txt", "/new.txt", "/dir/note.txt"];
let lspHandles: LspDocHandle[] = [];
beforeAll(async () => {
  usePreferencesStore.setState({
    lspActivation: { "rust-analyzer": "enabled" },
  });
  for (const path of LSP_PATHS) {
    const handle = await acquireDocExtension(path, "rs");
    if (!handle) throw new Error(`no language-server session for ${path}`);
    lspHandles.push(handle);
  }
});
afterAll(() => {
  for (const handle of lspHandles) handle.release();
  lspHandles = [];
});

function resetBoundary(): void {
  autoSave("off");
  workspace({ kind: "local" });
  desktop.mockReset();
  boundary.lspSent.length = 0;
  toasts = {
    dismiss: vi.spyOn(toast, "dismiss"),
    error: vi.spyOn(toast, "error"),
    warning: vi.spyOn(toast, "warning"),
  };
}

type HookProps = Parameters<typeof useDocument>[0];
type HookResult = ReturnType<typeof useDocument>;

/** One tab's document in React, as a pane holds it. */
function open(props: HookProps, options: { strict?: boolean } = {}) {
  const hook = renderHook((p: HookProps) => useDocument(p), {
    initialProps: props,
    reactStrictMode: options.strict ?? false,
  });
  return {
    get result(): HookResult {
      return hook.result.current;
    },
    rerender: (next: HookProps) => hook.rerender(next),
    unmount: () => hook.unmount(),
    /** Types `text` as the whole buffer. */
    edit: (text: string) => act(() => hook.result.current.onChange(text)),
  };
}

type Harness = ReturnType<typeof open>;

/** Waits out the desktop's answers already given, and what React makes of them. */
async function settle(_harness?: Harness): Promise<void> {
  await act(async () => {
    for (let tick = 0; tick < 20; tick += 1) await Promise.resolve();
  });
}

/** What a promise the hook returned settles to, with React's updates applied. */
async function outcome<T>(promise: Promise<T>): Promise<T> {
  let value!: T;
  await act(async () => {
    value = await promise;
  });
  return value;
}

type Deferred<T> = {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason: unknown) => void;
};

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

function text(content: string, mtime = 1, version = `version-${mtime}`) {
  return {
    kind: "text",
    content,
    size: content.length,
    mtime,
    version,
  } as const;
}

function written(mtime = 2, version = `version-${mtime}`) {
  return { status: "saved", mtime, version } as const;
}

function conflict(currentVersion = "external-version") {
  return { status: "version-conflict", currentVersion } as const;
}

const reads = () =>
  desktop.mock.calls.filter(([command]) => command === "fs_read_file");
const writes = () =>
  desktop.mock.calls.filter(([command]) => command === "fs_write_file");

/** The Overwrite action of the newest "changed on disk" warning. */
function overwriteAction(): () => void {
  const options = toasts.warning.mock.calls[0]?.[1] as unknown as {
    action: { onClick: () => void };
  };
  return () => act(() => options.action.onClick());
}

describe("useDocument authority fencing", () => {
  beforeEach(resetBoundary);

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("discards an old clean load and adopts only the committed new path", async () => {
    const oldRead = deferred<ReturnType<typeof text>>();
    const newRead = deferred<ReturnType<typeof text>>();
    desktop.mockImplementation((command, args) => {
      if (command !== "fs_read_file") throw new Error(`unexpected ${command}`);
      return args.path === "/old.txt" ? oldRead.promise : newRead.promise;
    });

    const harness = open({ path: "/old.txt" });
    harness.rerender({ path: "/new.txt" });
    oldRead.resolve(text("stale"));
    await settle(harness);
    expect(harness.result.doc.status).toBe("loading");

    newRead.resolve(text("fresh", 2));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "fresh",
      size: 5,
    });
    harness.unmount();
  });

  it("fences the first effect setup when StrictMode replays setup", async () => {
    const firstRead = deferred<ReturnType<typeof text>>();
    const replayRead = deferred<ReturnType<typeof text>>();
    desktop
      .mockImplementationOnce(() => firstRead.promise)
      .mockImplementationOnce(() => replayRead.promise);

    const harness = open({ path: "/note.txt" }, { strict: true });
    expect(desktop).toHaveBeenCalledTimes(2);

    firstRead.resolve(text("stale"));
    await settle(harness);
    expect(harness.result.doc.status).toBe("loading");

    replayRead.resolve(text("fresh", 2));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "fresh",
      size: 5,
    });
    harness.unmount();
  });

  it("keeps the newest same-generation reload when reads resolve in reverse", async () => {
    const firstReload = deferred<ReturnType<typeof text>>();
    const secondReload = deferred<ReturnType<typeof text>>();
    let count = 0;
    desktop.mockImplementation((command) => {
      if (command !== "fs_read_file") throw new Error(`unexpected ${command}`);
      count += 1;
      if (count === 1) return Promise.resolve(text("initial"));
      return count === 2 ? firstReload.promise : secondReload.promise;
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    expect(harness.result.reload()).toBe(true);

    secondReload.resolve(text("newest", 3));
    await settle(harness);
    expect(harness.result.doc).toMatchObject({
      status: "ready",
      content: "newest",
    });
    firstReload.resolve(text("stale", 2));
    await settle(harness);
    expect(harness.result.doc).toMatchObject({
      status: "ready",
      content: "newest",
    });
    harness.unmount();
  });

  it("permanently fences a pre-edit reload after the edit is saved", async () => {
    const oldReload = deferred<ReturnType<typeof text>>();
    let count = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") {
        count += 1;
        return count === 1
          ? Promise.resolve(text("initial", 1, "initial-version"))
          : oldReload.promise;
      }
      if (command === "fs_write_file") {
        return Promise.resolve(written(2, "saved-version"));
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);

    // R starts from the clean baseline, then S edits and commits while R is
    // still unresolved. Returning to clean must not make R authoritative again.
    expect(harness.result.reload()).toBe(true);
    harness.edit("committed edit");
    expect(await outcome(harness.result.save())).toBe(true);
    await settle(harness);
    expect(harness.result.dirty).toBe(false);

    oldReload.resolve(text("stale pre-save bytes", 9, "stale-version"));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "initial",
      size: 7,
    });

    // The committed save remains the baseline; stale R did not silently
    // replace it after the transient dirty/save-pending guards cleared.
    harness.edit("committed edit");
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("does not launch a reload while a save is pending, even if the buffer is clean", async () => {
    const write = deferred<ReturnType<typeof written>>();
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("X"));
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("A");
    const save = harness.result.save();
    await settle(harness);
    harness.edit("X");

    expect(harness.result.dirty).toBe(false);
    expect(harness.result.reload()).toBe(false);
    expect(reads()).toHaveLength(1);

    write.resolve(written(2));
    expect(await outcome(save)).toBe(true);
    harness.unmount();
  });

  it("does not adopt a reload that resolves while a save is pending", async () => {
    const reloadRead = deferred<ReturnType<typeof text>>();
    const write = deferred<ReturnType<typeof written>>();
    let count = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") {
        count += 1;
        return count === 1 ? Promise.resolve(text("X")) : reloadRead.promise;
      }
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    harness.edit("A");
    const save = harness.result.save();
    await settle(harness);
    harness.edit("X");
    expect(harness.result.dirty).toBe(false);

    reloadRead.resolve(text("external", 9, "external-version"));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "X",
      size: 1,
    });

    write.resolve(written(2));
    expect(await outcome(save)).toBe(true);
    harness.unmount();
  });

  it("fences an in-flight old-workspace read after a workspace switch", async () => {
    const oldReload = deferred<ReturnType<typeof text>>();
    const newWorkspaceRead = deferred<ReturnType<typeof text>>();
    workspace({ kind: "wsl", distro: "Ubuntu" });
    let initial = true;
    desktop.mockImplementation((command, args) => {
      if (command !== "fs_read_file") throw new Error(`unexpected ${command}`);
      if (initial) {
        initial = false;
        return Promise.resolve(text("initial"));
      }
      return (args.workspace as { distro: string }).distro === "Ubuntu"
        ? oldReload.promise
        : newWorkspaceRead.promise;
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    act(() => workspace({ kind: "wsl", distro: "Fedora" }));

    newWorkspaceRead.resolve(text("fedora", 3));
    await settle(harness);
    oldReload.resolve(text("ubuntu stale", 2));
    await settle(harness);
    expect(harness.result.doc).toMatchObject({
      status: "ready",
      content: "fedora",
    });
    const lastCall = desktop.mock.calls[desktop.mock.calls.length - 1];
    expect(lastCall?.[1]).toMatchObject({
      workspace: { kind: "wsl", distro: "Fedora" },
    });
    harness.unmount();
  });

  it("fences deferred reload and open-anyway reads after a clean path change", async () => {
    const reloadRead = deferred<ReturnType<typeof text>>();
    const forcedRead = deferred<ReturnType<typeof text>>();
    const newRead = deferred<ReturnType<typeof text>>();
    let initial = true;
    desktop.mockImplementation((command, args) => {
      if (command !== "fs_read_file") throw new Error(`unexpected ${command}`);
      if (initial) {
        initial = false;
        return Promise.resolve(text("initial"));
      }
      if (args.path === "/new.txt") return newRead.promise;
      return args.force ? forcedRead.promise : reloadRead.promise;
    });

    const harness = open({ path: "/old.txt" });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    act(() => harness.result.openAnyway());
    harness.rerender({ path: "/new.txt" });

    reloadRead.resolve(text("stale reload", 2));
    forcedRead.resolve(text("stale forced", 3));
    await settle(harness);
    expect(harness.result.doc.status).toBe("loading");

    newRead.resolve(text("new disk", 4));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "new disk",
      size: 8,
    });
    harness.unmount();
  });

  it("carries dirty content to a rename and fences the old write completion", async () => {
    const oldWrite = deferred<ReturnType<typeof written>>();
    const newWrite = deferred<ReturnType<typeof written>>();
    desktop.mockImplementation((command, args) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        expect(args.workspace).toEqual({ kind: "local" });
        return args.path === "/old.txt" ? oldWrite.promise : newWrite.promise;
      }
      throw new Error(`unexpected ${command}`);
    });

    const dirtyChanges = vi.fn();
    const harness = open({ path: "/old.txt", onDirtyChange: dirtyChanges });
    await settle(harness);
    harness.edit("dirty");
    expect(harness.result.dirty).toBe(true);

    const oldSave = harness.result.save();
    await settle(harness);
    harness.rerender({ path: "/new.txt", onDirtyChange: dirtyChanges });
    expect(harness.result.dirty).toBe(true);
    expect(reads().filter(([, args]) => args.path === "/new.txt")).toHaveLength(
      0,
    );

    oldWrite.resolve(written(2));
    await settle(harness);
    expect(await outcome(oldSave)).toBe(false);
    expect(harness.result.dirty).toBe(true);
    expect(didSaves()).toEqual([]);

    const newSave = harness.result.save();
    await settle(harness);
    const newWriteCall = writes().find(([, args]) => args.path === "/new.txt");
    expect(newWriteCall?.[1]).toMatchObject({
      content: "dirty",
      expectedVersion: "version-1",
      requireExisting: true,
      workspace: { kind: "local" },
    });
    newWrite.resolve(written(3));
    await settle(harness);
    expect(await outcome(newSave)).toBe(true);
    expect(harness.result.dirty).toBe(false);
    expect(didSaves()).toEqual(["/new.txt"]);
    harness.unmount();
  });

  it("cancels a scheduled old-path autosave when the dirty tab is renamed", async () => {
    fakeDelay();
    autoSave("afterDelay");
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/old.txt" });
    await settle(harness);
    harness.edit("dirty");
    harness.rerender({ path: "/new.txt" });
    act(() => vi.advanceTimersByTime(DELAY));
    await settle(harness);

    expect(writes()).toHaveLength(0);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("rearms autosave when an in-flight write makes a reverted buffer dirty", async () => {
    fakeDelay();
    autoSave("afterDelay");
    const firstWrite = deferred<ReturnType<typeof written>>();
    let diskContent = "X";
    let writeCalls = 0;
    desktop.mockImplementation((command, args) => {
      if (command === "fs_read_file") return Promise.resolve(text("X"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        const completion =
          writeCalls === 1 ? firstWrite.promise : Promise.resolve(written(3));
        return completion.then((result) => {
          diskContent = String(args.content ?? "");
          return result;
        });
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("A");
    act(() => vi.advanceTimersByTime(DELAY));
    await settle(harness);
    expect(writeCalls).toBe(1);

    harness.edit("X");
    expect(harness.result.dirty).toBe(false);
    expect(vi.getTimerCount()).toBe(0);

    firstWrite.resolve(written(2));
    await settle(harness);
    expect(harness.result.dirty).toBe(true);
    expect(vi.getTimerCount()).toBe(1);

    act(() => vi.advanceTimersByTime(DELAY));
    await settle(harness);
    expect(writeCalls).toBe(2);
    expect(writes().map(([, args]) => args.content)).toEqual(["A", "X"]);
    expect(diskContent).toBe("X");
    expect(harness.result.dirty).toBe(false);

    act(() => vi.advanceTimersByTime(DELAY));
    await settle(harness);
    expect(writeCalls).toBe(2);
    harness.unmount();
  });

  it("keeps edits made during a write dirty and uses one workspace snapshot", async () => {
    const write = deferred<ReturnType<typeof written>>();
    workspace({ kind: "wsl", distro: "Ubuntu" });
    desktop.mockImplementation((command, args) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        expect(args.workspace).toEqual({ kind: "wsl", distro: "Ubuntu" });
        return write.promise;
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("first edit");
    const save = harness.result.save();
    await settle(harness);
    harness.edit("second edit");
    write.resolve(written(2));
    await settle(harness);

    expect(await outcome(save)).toBe(true);
    expect(harness.result.dirty).toBe(true);
    expect(didSaves()).toEqual(["/note.txt"]);
    harness.unmount();
  });

  it("checks an overlapping save against the prior write's installed version", async () => {
    const firstWrite = deferred<ReturnType<typeof written>>();
    const secondWrite = deferred<ReturnType<typeof written>>();
    let writeCalls = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        return writeCalls === 1 ? firstWrite.promise : secondWrite.promise;
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("first");
    const firstSave = harness.result.save();
    await settle(harness);
    harness.edit("second");
    const secondSave = harness.result.save();
    await settle(harness);

    expect(writeCalls).toBe(1);
    expect(writes()).toHaveLength(1);
    firstWrite.resolve(written(2));
    await settle(harness);
    // EditorPane treats true as permission to launch an external formatter;
    // the superseded completion must update the baseline without granting it.
    expect(await outcome(firstSave)).toBe(false);
    expect(writeCalls).toBe(2);
    expect(toasts.warning).not.toHaveBeenCalled();
    expect(didSaves()).toHaveLength(1);
    expect(harness.result.dirty).toBe(true);

    expect(writes().map(([, args]) => args.content)).toEqual([
      "first",
      "second",
    ]);
    expect(writes().map(([, args]) => args.expectedVersion)).toEqual([
      "version-1",
      "version-2",
    ]);
    secondWrite.resolve(written(3));
    await settle(harness);
    expect(await outcome(secondSave)).toBe(true);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("keeps a CAS conflict dirty and overwrites the latest buffer unconditionally", async () => {
    let writeCalls = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") {
        return Promise.resolve(text("disk", 1, "version-1"));
      }
      if (command === "fs_write_file") {
        writeCalls += 1;
        return Promise.resolve(
          writeCalls === 1
            ? conflict("external-version")
            : written(3, "version-3"),
        );
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("first edit");
    expect(await outcome(harness.result.save())).toBe(false);
    await settle(harness);
    expect(harness.result.dirty).toBe(true);
    expect(toasts.warning).toHaveBeenCalledTimes(1);

    harness.edit("latest edit");
    overwriteAction()();
    await settle(harness);

    const calls = writes();
    expect(calls).toHaveLength(2);
    expect(calls[0]?.[1]).toMatchObject({
      content: "first edit",
      expectedVersion: "version-1",
    });
    expect(calls[1]?.[1]).toMatchObject({
      content: "latest edit",
      expectedVersion: null,
    });
    expect(harness.result.dirty).toBe(false);
    expect(didSaves()).toHaveLength(1);
    harness.unmount();
  });

  it("queues a revert to the old baseline behind an in-flight save", async () => {
    const firstWrite = deferred<ReturnType<typeof written>>();
    const secondWrite = deferred<ReturnType<typeof written>>();
    let diskContent = "X";
    let writeCalls = 0;
    desktop.mockImplementation((command, args) => {
      if (command === "fs_read_file") return Promise.resolve(text("X"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        const completion =
          writeCalls === 1 ? firstWrite.promise : secondWrite.promise;
        return completion.then((result) => {
          diskContent = String(args.content ?? "");
          return result;
        });
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("A");
    const firstSave = harness.result.save();
    await settle(harness);

    harness.edit("X");
    expect(harness.result.dirty).toBe(false);
    const revertSave = harness.result.save();
    await settle(harness);
    expect(writeCalls).toBe(1);

    firstWrite.resolve(written(2));
    expect(await outcome(firstSave)).toBe(false);
    await settle(harness);
    expect(writeCalls).toBe(2);
    expect(writes().map(([, args]) => args.content)).toEqual(["A", "X"]);

    secondWrite.resolve(written(3));
    expect(await outcome(revertSave)).toBe(true);
    await settle(harness);
    expect(diskContent).toBe("X");
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("runs a newer queued save after an earlier write rejects", async () => {
    const firstWrite = deferred<ReturnType<typeof written>>();
    const secondWrite = deferred<ReturnType<typeof written>>();
    let writeCalls = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        return writeCalls === 1 ? firstWrite.promise : secondWrite.promise;
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("first");
    const firstSave = harness.result.save();
    await settle(harness);
    harness.edit("second");
    const secondSave = harness.result.save();
    await settle(harness);

    firstWrite.reject(new Error("write denied"));
    expect(await outcome(firstSave)).toBe(false);
    await settle(harness);
    expect(writeCalls).toBe(2);
    expect(writes().map(([, args]) => args.content)).toEqual([
      "first",
      "second",
    ]);

    secondWrite.resolve(written(2));
    expect(await outcome(secondSave)).toBe(true);
    await settle(harness);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("fails closed when formatter adoption requires a version re-read that rejects", async () => {
    let count = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") {
        count += 1;
        return count === 1
          ? Promise.resolve(text("disk"))
          : Promise.reject(new Error("read denied"));
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    expect(await outcome(harness.result.save())).toBe(true);
    let adopted = "";
    act(() => {
      adopted = harness.result.adoptDiskText("formatted", 2);
    });
    expect(adopted).toBe("formatted");
    harness.edit("dirty");
    expect(await outcome(harness.result.save())).toBe(false);
    await settle(harness);

    expect(toasts.error).toHaveBeenCalledWith(
      "Unable to verify file on disk",
      expect.objectContaining({ description: "Error: read denied" }),
    );
    expect(writes()).toHaveLength(0);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("re-reads exact formatter output before the next conditional save", async () => {
    let count = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") {
        count += 1;
        return Promise.resolve(
          count === 1
            ? text("disk", 1, "version-1")
            : text("formatted\r\n", 2, "formatter-version"),
        );
      }
      if (command === "fs_write_file") {
        return Promise.resolve(written(3, "version-3"));
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/note.txt" });
    await settle(harness);
    expect(await outcome(harness.result.save())).toBe(true);
    let adopted = "";
    act(() => {
      adopted = harness.result.adoptDiskText("formatted\r\n", 2);
    });
    expect(adopted).toBe("formatted\n");
    harness.edit("edited\n");
    expect(await outcome(harness.result.save())).toBe(true);
    await settle(harness);

    expect(count).toBe(2);
    expect(writes()[0]?.[1]).toMatchObject({
      content: "edited\r\n",
      expectedVersion: "formatter-version",
    });
    harness.unmount();
  });

  it("routes dirty notifications only to the latest committed callback", async () => {
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const oldCallback = vi.fn();
    const newCallback = vi.fn();
    const harness = open({ path: "/note.txt", onDirtyChange: oldCallback });
    await settle(harness);
    oldCallback.mockClear();

    harness.rerender({ path: "/note.txt", onDirtyChange: newCallback });
    harness.edit("dirty");

    expect(oldCallback).not.toHaveBeenCalled();
    expect(newCallback).toHaveBeenCalledWith(true);
    harness.unmount();
  });

  it("rejects an external-format adoption after its save path changes", async () => {
    const newRead = deferred<ReturnType<typeof text>>();
    desktop.mockImplementation((command, args) => {
      if (command === "fs_read_file") {
        return args.path === "/old.txt"
          ? Promise.resolve(text("disk"))
          : newRead.promise;
      }
      if (command === "fs_write_file") return Promise.resolve(written(2));
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/old.txt" });
    await settle(harness);
    harness.edit("saved edit");
    expect(await outcome(harness.result.save())).toBe(true);
    await settle(harness);

    harness.rerender({ path: "/new.txt" });
    expect(harness.result.adoptDiskText("stale formatted", 9)).toBe("");
    expect(harness.result.doc.status).toBe("loading");
    newRead.resolve(text("new disk", 3));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "new disk",
      size: 8,
    });
    harness.unmount();
  });

  it("ignores a deferred initial read after unmount", async () => {
    const read = deferred<ReturnType<typeof text>>();
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return read.promise;
      throw new Error(`unexpected ${command}`);
    });
    const dirtyChange = vi.fn();
    const harness = open({ path: "/note.txt", onDirtyChange: dirtyChange });
    dirtyChange.mockClear();
    harness.unmount();

    read.resolve(text("late"));
    await settle();
    expect(harness.result.doc.status).toBe("loading");
    expect(dirtyChange).not.toHaveBeenCalled();
  });

  it("fences deferred write completion after unmount", async () => {
    const write = deferred<ReturnType<typeof written>>();
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });
    const dirtyChange = vi.fn();
    const harness = open({ path: "/note.txt", onDirtyChange: dirtyChange });
    await settle(harness);
    harness.edit("dirty");
    const save = harness.result.save();
    await settle(harness);
    dirtyChange.mockClear();
    harness.unmount();

    write.resolve(written(2));
    expect(await outcome(save)).toBe(false);
    await settle();
    expect(didSaves()).toEqual([]);
    expect(dirtyChange).not.toHaveBeenCalled();
  });

  it("fences deferred conflict handling after unmount", async () => {
    const write = deferred<ReturnType<typeof conflict>>();
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("dirty");
    const save = harness.result.save();
    await settle(harness);
    harness.unmount();

    write.resolve(conflict());
    expect(await outcome(save)).toBe(false);
    expect(toasts.warning).not.toHaveBeenCalled();
    expect(toasts.error).not.toHaveBeenCalled();
    expect(writes()).toHaveLength(1);
  });

  it("cancels a pending autosave timer on unmount", async () => {
    fakeDelay();
    autoSave("afterDelay");
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("dirty");
    harness.unmount();

    vi.advanceTimersByTime(DELAY);
    await settle();
    expect(writes()).toHaveLength(0);
  });

  it("makes delayed formatter adoption inert after unmount", async () => {
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const dirtyChange = vi.fn();
    const harness = open({ path: "/note.txt", onDirtyChange: dirtyChange });
    await settle(harness);
    expect(await outcome(harness.result.save())).toBe(true);
    const adoptAfterFormat = harness.result.adoptDiskText;
    dirtyChange.mockClear();
    harness.unmount();

    expect(adoptAfterFormat("formatted", 9)).toBe("disk");
    expect(dirtyChange).not.toHaveBeenCalled();
  });

  it("only the afterDelay mode arms the delay timer", async () => {
    fakeDelay();
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return Promise.resolve(written(2));
      throw new Error(`unexpected ${command}`);
    });
    for (const mode of ["off", "onFocusChange", "onWindowChange"] as const) {
      autoSave(mode);
      const harness = open({ path: `/${mode}.txt` });
      await settle(harness);
      harness.edit("dirty");
      act(() => vi.advanceTimersByTime(DELAY * 4));
      await settle(harness);
      expect(harness.result.dirty).toBe(true);
      harness.unmount();
    }
    expect(writes()).toHaveLength(0);
  });

  it("an afterDelay auto save on a file changed on disk warns and never overwrites", async () => {
    fakeDelay();
    autoSave("afterDelay");
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") {
        return Promise.resolve(text("disk", 1, "version-1"));
      }
      if (command === "fs_write_file") {
        return Promise.resolve(conflict("external-version"));
      }
      throw new Error(`unexpected ${command}`);
    });
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("mine");
    act(() => vi.advanceTimersByTime(DELAY));
    await settle(harness);
    act(() => vi.advanceTimersByTime(DELAY * 4));
    await settle(harness);

    expect(writes()).toHaveLength(1);
    expect(writes()[0]?.[1]).toMatchObject({ expectedVersion: "version-1" });
    expect(toasts.warning).toHaveBeenCalledWith(
      "File changed on disk",
      expect.objectContaining({ id: "save-conflict:/note.txt" }),
    );
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("needsSave reads the edit before the next render", async () => {
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    expect(harness.result.needsSave()).toBe(false);
    const { needsSave, onChange } = harness.result;
    act(() => {
      onChange("edit");
      // Asked inside the same turn as the edit, before React renders again.
      expect(needsSave()).toBe(true);
    });
    harness.unmount();
  });

  it("makes an old conflict action inert after a path generation change", async () => {
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return Promise.resolve(conflict());
      throw new Error(`unexpected ${command}`);
    });

    const harness = open({ path: "/old.txt" });
    await settle(harness);
    harness.edit("dirty");
    await outcome(harness.result.save());
    await settle(harness);
    const overwrite = overwriteAction();

    harness.rerender({ path: "/new.txt" });
    overwrite();
    await settle(harness);
    expect(writes()).toHaveLength(1);
    harness.unmount();
  });
});

/** Disk holds `S`; the first write (of `X`) waits on `firstWrite`. */
async function editBackDuringWrite() {
  const firstWrite = deferred<ReturnType<typeof written>>();
  let writeCalls = 0;
  desktop.mockImplementation((command) => {
    if (command === "fs_read_file") return Promise.resolve(text("S"));
    if (command === "fs_write_file") {
      writeCalls += 1;
      return writeCalls === 1
        ? firstWrite.promise
        : Promise.resolve(written(3));
    }
    throw new Error(`unexpected ${command}`);
  });
  const harness = open({ path: "/note.txt" });
  await settle(harness);
  harness.edit("X");
  const first = harness.result.save();
  await settle(harness);
  harness.edit("S");
  expect(harness.result.dirty).toBe(false);
  return { harness, first, firstWrite };
}

const writtenContents = () => writes().map(([, args]) => args.content);

describe("a save while a write is in flight", () => {
  beforeEach(resetBoundary);
  afterEach(() => vi.restoreAllMocks());

  it("Cmd+S after typing back to the saved text still writes it", async () => {
    const { harness, first, firstWrite } = await editBackDuringWrite();
    const shortcut = saveActiveEditor(harness.result);
    firstWrite.resolve(written(2));
    await outcome(first);
    await outcome(shortcut ?? Promise.resolve(false));
    await settle(harness);
    expect(writtenContents()).toEqual(["X", "S"]);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("a focus or window trigger in the same window still writes it", async () => {
    const { harness, first, firstWrite } = await editBackDuringWrite();
    const trigger = createSingleFlightSave(harness.result)();
    expect(trigger).not.toBeNull();
    firstWrite.resolve(written(2));
    await outcome(first);
    await outcome(trigger ?? Promise.resolve(false));
    await settle(harness);
    expect(writtenContents()).toEqual(["X", "S"]);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });
});

describe("a failed write", () => {
  beforeEach(resetBoundary);

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  function failingWrites(outcomes: ("fail" | "ok")[]) {
    let writeCalls = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        const result = outcomes[writeCalls] ?? "ok";
        writeCalls += 1;
        return result === "fail"
          ? Promise.reject(new Error("disk full"))
          : Promise.resolve(written(2 + writeCalls));
      }
      throw new Error(`unexpected ${command}`);
    });
  }

  const failureToast = [
    "Couldn't save note.txt",
    { id: "save-error:/note.txt", description: "Error: disk full" },
  ];

  it("names the file and the reason, and the file stays dirty", async () => {
    failingWrites(["fail"]);
    const harness = open({ path: "/dir/note.txt" });
    await settle(harness);
    harness.edit("mine");
    expect(await outcome(harness.result.save())).toBe(false);
    await settle(harness);
    expect(toasts.error).toHaveBeenCalledWith("Couldn't save note.txt", {
      id: "save-error:/dir/note.txt",
      description: "Error: disk full",
    });
    expect(harness.result.dirty).toBe(true);
    expect(didSaves()).toEqual([]);
    harness.unmount();
  });

  it("repeated failures reuse one toast, and a later save clears it", async () => {
    failingWrites(["fail", "fail", "ok"]);
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("mine");
    await outcome(harness.result.save());
    await outcome(harness.result.save());
    expect(toasts.error.mock.calls).toEqual([failureToast, failureToast]);
    expect(toasts.dismiss).not.toHaveBeenCalled();
    expect(await outcome(harness.result.save())).toBe(true);
    await settle(harness);
    expect(toasts.dismiss).toHaveBeenCalledWith("save-error:/note.txt");
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("an afterDelay auto save that fails says so", async () => {
    fakeDelay();
    autoSave("afterDelay");
    failingWrites(["fail"]);
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("mine");
    act(() => vi.advanceTimersByTime(DELAY));
    await settle(harness);
    expect(toasts.error.mock.calls).toEqual([failureToast]);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("an Overwrite after a conflict that fails says so", async () => {
    let writeCalls = 0;
    desktop.mockImplementation((command) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        return writeCalls === 1
          ? Promise.resolve(conflict())
          : Promise.reject(new Error("disk full"));
      }
      throw new Error(`unexpected ${command}`);
    });
    const harness = open({ path: "/note.txt" });
    await settle(harness);
    harness.edit("mine");
    await outcome(harness.result.save());
    overwriteAction()();
    await settle(harness);
    expect(toasts.error.mock.calls).toEqual([failureToast]);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });
});
