import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Cleanup = () => void;
type Effect = () => undefined | Cleanup;
type EffectSlot = {
  deps: readonly unknown[] | undefined;
  cleanup?: Cleanup;
  effect: Effect;
  layout: boolean;
};
type MemoSlot<T> = {
  deps: readonly unknown[] | undefined;
  value: T;
};
type PendingEffect = {
  effect: Effect;
  slot: EffectSlot;
};

interface ActiveHooks {
  state<T>(initial: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void];
  ref<T>(initial: T): { current: T };
  callback<T>(callback: T, deps: readonly unknown[]): T;
  effect(
    effect: Effect,
    deps: readonly unknown[] | undefined,
    layout: boolean,
  ): void;
}

let activeHooks: ActiveHooks | null = null;

const mocks = vi.hoisted(() => ({
  autoSaveMode: "off",
  autoSaveDelay: 25,
  invoke: vi.fn(),
  notifySaved: vi.fn(),
  toastDismiss: vi.fn(),
  toastError: vi.fn(),
  toastWarning: vi.fn(),
  workspace: { kind: "local" } as
    | { kind: "local" }
    | { kind: "wsl"; distro: string },
}));

vi.mock("react", () => ({
  useState<T>(initial: T | (() => T)) {
    if (!activeHooks) throw new Error("hook called outside test harness");
    return activeHooks.state(initial);
  },
  useRef<T>(initial: T) {
    if (!activeHooks) throw new Error("hook called outside test harness");
    return activeHooks.ref(initial);
  },
  useCallback<T>(callback: T, deps: readonly unknown[]) {
    if (!activeHooks) throw new Error("hook called outside test harness");
    return activeHooks.callback(callback, deps);
  },
  useEffect(effect: Effect, deps?: readonly unknown[]) {
    if (!activeHooks) throw new Error("hook called outside test harness");
    activeHooks.effect(effect, deps, false);
  },
  useLayoutEffect(effect: Effect, deps?: readonly unknown[]) {
    if (!activeHooks) throw new Error("hook called outside test harness");
    activeHooks.effect(effect, deps, true);
  },
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@/modules/lsp", () => ({
  notifyDocumentSaved: mocks.notifySaved,
}));
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (
    selector: (state: {
      editorAutoSaveMode: string;
      editorAutoSaveDelay: number;
    }) => unknown,
  ) =>
    selector({
      editorAutoSaveMode: mocks.autoSaveMode,
      editorAutoSaveDelay: mocks.autoSaveDelay,
    }),
}));
vi.mock("@/modules/workspace", () => ({
  useWorkspaceEnvStore: (
    selector: (state: { env: typeof mocks.workspace }) => unknown,
  ) => selector({ env: mocks.workspace }),
  workspaceScopeKey: (workspace: typeof mocks.workspace) =>
    workspace.kind === "wsl" ? `wsl:${workspace.distro}` : "local",
}));
vi.mock("sonner", () => ({
  toast: {
    dismiss: mocks.toastDismiss,
    error: mocks.toastError,
    warning: mocks.toastWarning,
  },
}));

import { createSingleFlightSave } from "./autoSave";
import { saveActiveEditor } from "./saveShortcut";
import { useDocument } from "./useDocument";

function depsEqual(
  left: readonly unknown[] | undefined,
  right: readonly unknown[] | undefined,
): boolean {
  return (
    left !== undefined &&
    right !== undefined &&
    left.length === right.length &&
    left.every((value, index) => Object.is(value, right[index]))
  );
}

/**
 * Minimal deterministic hook runner for this node-only test suite.
 *
 * It implements only the React hooks useDocument consumes, preserving
 * commit-time layout/passive effect ordering without adding a DOM dependency.
 */
class HookHarness<Props, Result> implements ActiveHooks {
  private readonly slots: unknown[] = [];
  private cursor = 0;
  private needsRender = false;
  private layoutEffects: PendingEffect[] = [];
  private passiveEffects: PendingEffect[] = [];
  private props: Props;
  private resultValue: Result | null = null;

  constructor(
    private readonly hook: (props: Props) => Result,
    initialProps: Props,
  ) {
    this.props = initialProps;
    this.flush();
  }

  get result(): Result {
    if (this.resultValue === null) throw new Error("hook has not rendered");
    return this.resultValue;
  }

  state<T>(initial: T | (() => T)): [T, (next: T | ((prev: T) => T)) => void] {
    const slot = this.cursor++;
    if (!(slot in this.slots)) {
      this.slots[slot] =
        typeof initial === "function" ? (initial as () => T)() : initial;
    }
    const setState = (next: T | ((prev: T) => T)) => {
      const previous = this.slots[slot] as T;
      const value =
        typeof next === "function" ? (next as (prev: T) => T)(previous) : next;
      if (Object.is(previous, value)) return;
      this.slots[slot] = value;
      this.needsRender = true;
    };
    return [this.slots[slot] as T, setState];
  }

  ref<T>(initial: T): { current: T } {
    const slot = this.cursor++;
    if (!(slot in this.slots)) this.slots[slot] = { current: initial };
    return this.slots[slot] as { current: T };
  }

  callback<T>(callback: T, deps: readonly unknown[]): T {
    const slot = this.cursor++;
    const previous = this.slots[slot] as MemoSlot<T> | undefined;
    if (previous && depsEqual(previous.deps, deps)) return previous.value;
    this.slots[slot] = { deps, value: callback } satisfies MemoSlot<T>;
    return callback;
  }

  effect(
    effect: Effect,
    deps: readonly unknown[] | undefined,
    layout: boolean,
  ): void {
    const slot = this.cursor++;
    const previous = this.slots[slot] as EffectSlot | undefined;
    if (previous && depsEqual(previous.deps, deps)) return;
    const next: EffectSlot = {
      deps,
      cleanup: previous?.cleanup,
      effect,
      layout,
    };
    this.slots[slot] = next;
    (layout ? this.layoutEffects : this.passiveEffects).push({
      effect,
      slot: next,
    });
  }

  rerender(props: Props): void {
    this.props = props;
    this.needsRender = true;
    this.flush();
  }

  flush(): void {
    do {
      this.needsRender = false;
      this.cursor = 0;
      this.layoutEffects = [];
      this.passiveEffects = [];
      activeHooks = this;
      this.resultValue = this.hook(this.props);
      activeHooks = null;
      this.runEffects(this.layoutEffects);
    } while (this.needsRender);
    this.runEffects(this.passiveEffects);
    if (this.needsRender) this.flush();
  }

  unmount(): void {
    for (const slot of this.slots) {
      const effectSlot = slot as EffectSlot | undefined;
      if (typeof effectSlot?.effect !== "function") continue;
      effectSlot.cleanup?.();
      effectSlot.cleanup = undefined;
    }
  }

  /** Replays committed effect setup after cleanup, matching StrictMode's probe. */
  replayEffects(): void {
    const effectSlots = this.slots.filter(
      (slot): slot is EffectSlot =>
        typeof (slot as EffectSlot | undefined)?.effect === "function",
    );
    for (const slot of effectSlots) {
      slot.cleanup?.();
      slot.cleanup = undefined;
    }
    for (const layout of [true, false]) {
      for (const slot of effectSlots) {
        if (slot.layout !== layout) continue;
        slot.cleanup = slot.effect() || undefined;
      }
    }
    if (this.needsRender) this.flush();
  }

  private runEffects(pending: PendingEffect[]): void {
    for (const { effect, slot } of pending) {
      slot.cleanup?.();
      slot.cleanup = effect() || undefined;
    }
  }
}

type HookProps = Parameters<typeof useDocument>[0];
type HookResult = ReturnType<typeof useDocument>;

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

async function settle(
  harness: HookHarness<HookProps, HookResult>,
): Promise<void> {
  for (let tick = 0; tick < 5; tick += 1) await Promise.resolve();
  harness.flush();
}

describe("useDocument authority fencing", () => {
  beforeEach(() => {
    mocks.autoSaveMode = "off";
    mocks.autoSaveDelay = 25;
    mocks.workspace = { kind: "local" };
    mocks.invoke.mockReset();
    mocks.notifySaved.mockReset();
    mocks.toastDismiss.mockReset();
    mocks.toastError.mockReset();
    mocks.toastWarning.mockReset();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("discards an old clean load and adopts only the committed new path", async () => {
    const oldRead = deferred<ReturnType<typeof text>>();
    const newRead = deferred<ReturnType<typeof text>>();
    mocks.invoke.mockImplementation(
      (command: string, args: { path: string }) => {
        if (command !== "fs_read_file")
          throw new Error(`unexpected ${command}`);
        return args.path === "/old.txt" ? oldRead.promise : newRead.promise;
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/old.txt",
    });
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
    mocks.invoke
      .mockImplementationOnce(() => firstRead.promise)
      .mockImplementationOnce(() => replayRead.promise);

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    harness.replayEffects();
    expect(mocks.invoke).toHaveBeenCalledTimes(2);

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
    let reads = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command !== "fs_read_file") throw new Error(`unexpected ${command}`);
      reads += 1;
      if (reads === 1) return Promise.resolve(text("initial"));
      return reads === 2 ? firstReload.promise : secondReload.promise;
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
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
    let reads = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") {
        reads += 1;
        return reads === 1
          ? Promise.resolve(text("initial", 1, "initial-version"))
          : oldReload.promise;
      }
      if (command === "fs_write_file") {
        return Promise.resolve(written(2, "saved-version"));
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);

    // R starts from the clean baseline, then S edits and commits while R is
    // still unresolved. Returning to clean must not make R authoritative again.
    expect(harness.result.reload()).toBe(true);
    harness.result.onChange("committed edit");
    harness.flush();
    await expect(harness.result.save()).resolves.toBe(true);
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
    harness.result.onChange("committed edit");
    harness.flush();
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("does not launch a reload while a save is pending, even if the buffer is clean", async () => {
    const write = deferred<ReturnType<typeof written>>();
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("X"));
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("A");
    harness.flush();
    const save = harness.result.save();
    await settle(harness);
    harness.result.onChange("X");
    harness.flush();

    expect(harness.result.dirty).toBe(false);
    expect(harness.result.reload()).toBe(false);
    expect(
      mocks.invoke.mock.calls.filter(([command]) => command === "fs_read_file"),
    ).toHaveLength(1);

    write.resolve(written(2));
    await expect(save).resolves.toBe(true);
    harness.unmount();
  });

  it("does not adopt a reload that resolves while a save is pending", async () => {
    const reloadRead = deferred<ReturnType<typeof text>>();
    const write = deferred<ReturnType<typeof written>>();
    let reads = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") {
        reads += 1;
        return reads === 1 ? Promise.resolve(text("X")) : reloadRead.promise;
      }
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    harness.result.onChange("A");
    harness.flush();
    const save = harness.result.save();
    await settle(harness);
    harness.result.onChange("X");
    harness.flush();
    expect(harness.result.dirty).toBe(false);

    reloadRead.resolve(text("external", 9, "external-version"));
    await settle(harness);
    expect(harness.result.doc).toEqual({
      status: "ready",
      content: "X",
      size: 1,
    });

    write.resolve(written(2));
    await expect(save).resolves.toBe(true);
    harness.unmount();
  });

  it("fences an in-flight old-workspace read after a workspace switch", async () => {
    const oldReload = deferred<ReturnType<typeof text>>();
    const newWorkspaceRead = deferred<ReturnType<typeof text>>();
    mocks.workspace = { kind: "wsl", distro: "Ubuntu" };
    let initial = true;
    mocks.invoke.mockImplementation(
      (command: string, args: { workspace: unknown }) => {
        if (command !== "fs_read_file")
          throw new Error(`unexpected ${command}`);
        if (initial) {
          initial = false;
          return Promise.resolve(text("initial"));
        }
        return (args.workspace as { distro: string }).distro === "Ubuntu"
          ? oldReload.promise
          : newWorkspaceRead.promise;
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    mocks.workspace = { kind: "wsl", distro: "Fedora" };
    harness.rerender({ path: "/note.txt" });

    newWorkspaceRead.resolve(text("fedora", 3));
    await settle(harness);
    oldReload.resolve(text("ubuntu stale", 2));
    await settle(harness);
    expect(harness.result.doc).toMatchObject({
      status: "ready",
      content: "fedora",
    });
    const lastCall =
      mocks.invoke.mock.calls[mocks.invoke.mock.calls.length - 1];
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
    mocks.invoke.mockImplementation(
      (command: string, args: { path: string; force: boolean }) => {
        if (command !== "fs_read_file")
          throw new Error(`unexpected ${command}`);
        if (initial) {
          initial = false;
          return Promise.resolve(text("initial"));
        }
        if (args.path === "/new.txt") return newRead.promise;
        return args.force ? forcedRead.promise : reloadRead.promise;
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/old.txt",
    });
    await settle(harness);
    expect(harness.result.reload()).toBe(true);
    harness.result.openAnyway();
    harness.flush();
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
    mocks.invoke.mockImplementation(
      (command: string, args: { path: string; workspace: unknown }) => {
        if (command === "fs_read_file") return Promise.resolve(text("disk"));
        if (command === "fs_write_file") {
          expect(args.workspace).toEqual({ kind: "local" });
          return args.path === "/old.txt" ? oldWrite.promise : newWrite.promise;
        }
        throw new Error(`unexpected ${command}`);
      },
    );

    const dirtyChanges = vi.fn();
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/old.txt",
      onDirtyChange: dirtyChanges,
    });
    await settle(harness);
    harness.result.onChange("dirty");
    harness.flush();
    expect(harness.result.dirty).toBe(true);

    const oldSave = harness.result.save();
    await settle(harness);
    harness.rerender({
      path: "/new.txt",
      onDirtyChange: dirtyChanges,
    });
    expect(harness.result.dirty).toBe(true);
    expect(
      mocks.invoke.mock.calls.filter(
        ([command, args]) =>
          command === "fs_read_file" &&
          (args as { path: string }).path === "/new.txt",
      ),
    ).toHaveLength(0);

    oldWrite.resolve(written(2));
    await settle(harness);
    await expect(oldSave).resolves.toBe(false);
    expect(harness.result.dirty).toBe(true);
    expect(mocks.notifySaved).not.toHaveBeenCalled();

    const newSave = harness.result.save();
    await settle(harness);
    const newWriteCall = mocks.invoke.mock.calls.find(
      ([command, args]) =>
        command === "fs_write_file" &&
        (args as { path: string }).path === "/new.txt",
    );
    expect(newWriteCall?.[1]).toMatchObject({
      content: "dirty",
      expectedVersion: "version-1",
      requireExisting: true,
      workspace: { kind: "local" },
    });
    newWrite.resolve(written(3));
    await settle(harness);
    await expect(newSave).resolves.toBe(true);
    expect(harness.result.dirty).toBe(false);
    expect(mocks.notifySaved).toHaveBeenCalledWith("/new.txt");
    harness.unmount();
  });

  it("cancels a scheduled old-path autosave when the dirty tab is renamed", async () => {
    vi.useFakeTimers();
    mocks.autoSaveMode = "afterDelay";
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/old.txt",
    });
    await settle(harness);
    harness.result.onChange("dirty");
    harness.flush();
    harness.rerender({ path: "/new.txt" });
    vi.advanceTimersByTime(mocks.autoSaveDelay);
    await settle(harness);

    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(0);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("rearms autosave when an in-flight write makes a reverted buffer dirty", async () => {
    vi.useFakeTimers();
    mocks.autoSaveMode = "afterDelay";
    const firstWrite = deferred<ReturnType<typeof written>>();
    let diskContent = "X";
    let writeCalls = 0;
    mocks.invoke.mockImplementation(
      (command: string, args?: { content?: string }) => {
        if (command === "fs_read_file") return Promise.resolve(text("X"));
        if (command === "fs_write_file") {
          writeCalls += 1;
          const completion =
            writeCalls === 1 ? firstWrite.promise : Promise.resolve(written(3));
          return completion.then((result) => {
            diskContent = args?.content ?? "";
            return result;
          });
        }
        throw new Error(`unexpected ${command}`);
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("A");
    harness.flush();
    vi.advanceTimersByTime(mocks.autoSaveDelay);
    await settle(harness);
    expect(writeCalls).toBe(1);

    harness.result.onChange("X");
    harness.flush();
    expect(harness.result.dirty).toBe(false);
    expect(vi.getTimerCount()).toBe(0);

    firstWrite.resolve(written(2));
    await settle(harness);
    expect(harness.result.dirty).toBe(true);
    expect(vi.getTimerCount()).toBe(1);

    vi.advanceTimersByTime(mocks.autoSaveDelay);
    await settle(harness);
    expect(writeCalls).toBe(2);
    expect(
      mocks.invoke.mock.calls
        .filter(([command]) => command === "fs_write_file")
        .map(([, args]) => (args as { content: string }).content),
    ).toEqual(["A", "X"]);
    expect(diskContent).toBe("X");
    expect(harness.result.dirty).toBe(false);

    vi.advanceTimersByTime(mocks.autoSaveDelay);
    await settle(harness);
    expect(writeCalls).toBe(2);
    harness.unmount();
  });

  it("keeps edits made during a write dirty and uses one workspace snapshot", async () => {
    const write = deferred<ReturnType<typeof written>>();
    mocks.workspace = { kind: "wsl", distro: "Ubuntu" };
    mocks.invoke.mockImplementation(
      (command: string, args: { workspace: unknown }) => {
        if (command === "fs_read_file") return Promise.resolve(text("disk"));
        if (command === "fs_write_file") {
          expect(args.workspace).toEqual({
            kind: "wsl",
            distro: "Ubuntu",
          });
          return write.promise;
        }
        throw new Error(`unexpected ${command}`);
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("first edit");
    harness.flush();
    const save = harness.result.save();
    await settle(harness);
    harness.result.onChange("second edit");
    harness.flush();
    write.resolve(written(2));
    await settle(harness);

    await expect(save).resolves.toBe(true);
    expect(harness.result.dirty).toBe(true);
    expect(mocks.notifySaved).toHaveBeenCalledWith("/note.txt");
    harness.unmount();
  });

  it("checks an overlapping save against the prior write's installed version", async () => {
    const firstWrite = deferred<ReturnType<typeof written>>();
    const secondWrite = deferred<ReturnType<typeof written>>();
    let writeCalls = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        return writeCalls === 1 ? firstWrite.promise : secondWrite.promise;
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("first");
    harness.flush();
    const firstSave = harness.result.save();
    await settle(harness);
    harness.result.onChange("second");
    harness.flush();
    const secondSave = harness.result.save();
    await settle(harness);

    expect(writeCalls).toBe(1);
    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(1);
    firstWrite.resolve(written(2));
    await settle(harness);
    // EditorPane treats true as permission to launch an external formatter;
    // the superseded completion must update the baseline without granting it.
    await expect(firstSave).resolves.toBe(false);
    expect(writeCalls).toBe(2);
    expect(mocks.toastWarning).not.toHaveBeenCalled();
    expect(mocks.notifySaved).toHaveBeenCalledTimes(1);
    expect(harness.result.dirty).toBe(true);

    const writes = mocks.invoke.mock.calls.filter(
      ([command]) => command === "fs_write_file",
    );
    expect(
      writes.map(([, args]) => (args as { content: string }).content),
    ).toEqual(["first", "second"]);
    expect(
      writes.map(
        ([, args]) => (args as { expectedVersion: string }).expectedVersion,
      ),
    ).toEqual(["version-1", "version-2"]);
    secondWrite.resolve(written(3));
    await settle(harness);
    await expect(secondSave).resolves.toBe(true);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("keeps a CAS conflict dirty and overwrites the latest buffer unconditionally", async () => {
    let writes = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") {
        return Promise.resolve(text("disk", 1, "version-1"));
      }
      if (command === "fs_write_file") {
        writes += 1;
        return Promise.resolve(
          writes === 1 ? conflict("external-version") : written(3, "version-3"),
        );
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("first edit");
    harness.flush();
    await expect(harness.result.save()).resolves.toBe(false);
    await settle(harness);
    expect(harness.result.dirty).toBe(true);
    expect(mocks.toastWarning).toHaveBeenCalledTimes(1);

    harness.result.onChange("latest edit");
    harness.flush();
    const options = mocks.toastWarning.mock.calls[0]?.[1] as {
      action: { onClick: () => void };
    };
    options.action.onClick();
    await settle(harness);

    const calls = mocks.invoke.mock.calls.filter(
      ([command]) => command === "fs_write_file",
    );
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
    expect(mocks.notifySaved).toHaveBeenCalledTimes(1);
    harness.unmount();
  });

  it("queues a revert to the old baseline behind an in-flight save", async () => {
    const firstWrite = deferred<ReturnType<typeof written>>();
    const secondWrite = deferred<ReturnType<typeof written>>();
    let diskContent = "X";
    let writeCalls = 0;
    mocks.invoke.mockImplementation(
      (command: string, args?: { content?: string }) => {
        if (command === "fs_read_file") return Promise.resolve(text("X"));
        if (command === "fs_write_file") {
          writeCalls += 1;
          const completion =
            writeCalls === 1 ? firstWrite.promise : secondWrite.promise;
          return completion.then((result) => {
            diskContent = args?.content ?? "";
            return result;
          });
        }
        throw new Error(`unexpected ${command}`);
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("A");
    harness.flush();
    const firstSave = harness.result.save();
    await settle(harness);

    harness.result.onChange("X");
    harness.flush();
    expect(harness.result.dirty).toBe(false);
    const revertSave = harness.result.save();
    await settle(harness);
    expect(writeCalls).toBe(1);

    firstWrite.resolve(written(2));
    await expect(firstSave).resolves.toBe(false);
    await settle(harness);
    expect(writeCalls).toBe(2);
    expect(
      mocks.invoke.mock.calls
        .filter(([command]) => command === "fs_write_file")
        .map(([, args]) => (args as { content: string }).content),
    ).toEqual(["A", "X"]);

    secondWrite.resolve(written(3));
    await expect(revertSave).resolves.toBe(true);
    await settle(harness);
    expect(diskContent).toBe("X");
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("runs a newer queued save after an earlier write rejects", async () => {
    const firstWrite = deferred<ReturnType<typeof written>>();
    const secondWrite = deferred<ReturnType<typeof written>>();
    let writeCalls = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        writeCalls += 1;
        return writeCalls === 1 ? firstWrite.promise : secondWrite.promise;
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("first");
    harness.flush();
    const firstSave = harness.result.save();
    await settle(harness);
    harness.result.onChange("second");
    harness.flush();
    const secondSave = harness.result.save();
    await settle(harness);

    firstWrite.reject(new Error("write denied"));
    await expect(firstSave).resolves.toBe(false);
    await settle(harness);
    expect(writeCalls).toBe(2);
    expect(
      mocks.invoke.mock.calls
        .filter(([command]) => command === "fs_write_file")
        .map(([, args]) => (args as { content: string }).content),
    ).toEqual(["first", "second"]);

    secondWrite.resolve(written(2));
    await expect(secondSave).resolves.toBe(true);
    await settle(harness);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("fails closed when formatter adoption requires a version re-read that rejects", async () => {
    let reads = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") {
        reads += 1;
        return reads === 1
          ? Promise.resolve(text("disk"))
          : Promise.reject(new Error("read denied"));
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    await expect(harness.result.save()).resolves.toBe(true);
    expect(harness.result.adoptDiskText("formatted", 2)).toBe("formatted");
    harness.result.onChange("dirty");
    harness.flush();
    await expect(harness.result.save()).resolves.toBe(false);
    await settle(harness);

    expect(mocks.toastError).toHaveBeenCalledWith(
      "Unable to verify file on disk",
      expect.objectContaining({ description: "Error: read denied" }),
    );
    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(0);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("re-reads exact formatter output before the next conditional save", async () => {
    let reads = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") {
        reads += 1;
        return Promise.resolve(
          reads === 1
            ? text("disk", 1, "version-1")
            : text("formatted\r\n", 2, "formatter-version"),
        );
      }
      if (command === "fs_write_file") {
        return Promise.resolve(written(3, "version-3"));
      }
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    await expect(harness.result.save()).resolves.toBe(true);
    expect(harness.result.adoptDiskText("formatted\r\n", 2)).toBe(
      "formatted\n",
    );
    harness.result.onChange("edited\n");
    harness.flush();
    await expect(harness.result.save()).resolves.toBe(true);
    await settle(harness);

    expect(reads).toBe(2);
    const write = mocks.invoke.mock.calls.find(
      ([command]) => command === "fs_write_file",
    );
    expect(write?.[1]).toMatchObject({
      content: "edited\r\n",
      expectedVersion: "formatter-version",
    });
    harness.unmount();
  });

  it("routes dirty notifications only to the latest committed callback", async () => {
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const oldCallback = vi.fn();
    const newCallback = vi.fn();
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
      onDirtyChange: oldCallback,
    });
    await settle(harness);
    oldCallback.mockClear();

    harness.rerender({
      path: "/note.txt",
      onDirtyChange: newCallback,
    });
    harness.result.onChange("dirty");
    harness.flush();

    expect(oldCallback).not.toHaveBeenCalled();
    expect(newCallback).toHaveBeenCalledWith(true);
    harness.unmount();
  });

  it("rejects an external-format adoption after its save path changes", async () => {
    const newRead = deferred<ReturnType<typeof text>>();
    mocks.invoke.mockImplementation(
      (command: string, args: { path: string }) => {
        if (command === "fs_read_file") {
          return args.path === "/old.txt"
            ? Promise.resolve(text("disk"))
            : newRead.promise;
        }
        if (command === "fs_write_file") return Promise.resolve(written(2));
        throw new Error(`unexpected ${command}`);
      },
    );

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/old.txt",
    });
    await settle(harness);
    harness.result.onChange("saved edit");
    harness.flush();
    await expect(harness.result.save()).resolves.toBe(true);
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
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return read.promise;
      throw new Error(`unexpected ${command}`);
    });
    const dirtyChange = vi.fn();
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
      onDirtyChange: dirtyChange,
    });
    dirtyChange.mockClear();
    harness.unmount();

    read.resolve(text("late"));
    for (let tick = 0; tick < 5; tick += 1) await Promise.resolve();
    expect(harness.result.doc.status).toBe("loading");
    expect(dirtyChange).not.toHaveBeenCalled();
  });

  it("fences deferred write completion after unmount", async () => {
    const write = deferred<ReturnType<typeof written>>();
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });
    const dirtyChange = vi.fn();
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
      onDirtyChange: dirtyChange,
    });
    await settle(harness);
    harness.result.onChange("dirty");
    harness.flush();
    const save = harness.result.save();
    await settle(harness);
    dirtyChange.mockClear();
    harness.unmount();

    write.resolve(written(2));
    await expect(save).resolves.toBe(false);
    expect(mocks.notifySaved).not.toHaveBeenCalled();
    expect(dirtyChange).not.toHaveBeenCalled();
  });

  it("fences deferred conflict handling after unmount", async () => {
    const write = deferred<ReturnType<typeof conflict>>();
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return write.promise;
      throw new Error(`unexpected ${command}`);
    });
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("dirty");
    harness.flush();
    const save = harness.result.save();
    await settle(harness);
    harness.unmount();

    write.resolve(conflict());
    await expect(save).resolves.toBe(false);
    expect(mocks.toastWarning).not.toHaveBeenCalled();
    expect(mocks.toastError).not.toHaveBeenCalled();
    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(1);
  });

  it("cancels a pending autosave timer on unmount", async () => {
    vi.useFakeTimers();
    mocks.autoSaveMode = "afterDelay";
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("dirty");
    harness.flush();
    harness.unmount();

    vi.advanceTimersByTime(mocks.autoSaveDelay);
    for (let tick = 0; tick < 5; tick += 1) await Promise.resolve();
    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(0);
  });

  it("makes delayed formatter adoption inert after unmount", async () => {
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const dirtyChange = vi.fn();
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
      onDirtyChange: dirtyChange,
    });
    await settle(harness);
    await expect(harness.result.save()).resolves.toBe(true);
    const adoptAfterFormat = harness.result.adoptDiskText;
    dirtyChange.mockClear();
    harness.unmount();

    expect(adoptAfterFormat("formatted", 9)).toBe("disk");
    expect(dirtyChange).not.toHaveBeenCalled();
  });

  it("only the afterDelay mode arms the delay timer", async () => {
    vi.useFakeTimers();
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return Promise.resolve(written(2));
      throw new Error(`unexpected ${command}`);
    });
    for (const mode of ["off", "onFocusChange", "onWindowChange"]) {
      mocks.autoSaveMode = mode;
      const harness = new HookHarness<HookProps, HookResult>(useDocument, {
        path: `/${mode}.txt`,
      });
      await settle(harness);
      harness.result.onChange("dirty");
      harness.flush();
      vi.advanceTimersByTime(mocks.autoSaveDelay * 4);
      await settle(harness);
      expect(harness.result.dirty).toBe(true);
      harness.unmount();
    }
    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(0);
  });

  it("an afterDelay auto save on a file changed on disk warns and never overwrites", async () => {
    vi.useFakeTimers();
    mocks.autoSaveMode = "afterDelay";
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") {
        return Promise.resolve(text("disk", 1, "version-1"));
      }
      if (command === "fs_write_file") {
        return Promise.resolve(conflict("external-version"));
      }
      throw new Error(`unexpected ${command}`);
    });
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("mine");
    harness.flush();
    vi.advanceTimersByTime(mocks.autoSaveDelay);
    await settle(harness);
    vi.advanceTimersByTime(mocks.autoSaveDelay * 4);
    await settle(harness);

    const writes = mocks.invoke.mock.calls.filter(
      ([command]) => command === "fs_write_file",
    );
    expect(writes).toHaveLength(1);
    expect(writes[0]?.[1]).toMatchObject({ expectedVersion: "version-1" });
    expect(mocks.toastWarning).toHaveBeenCalledWith(
      "File changed on disk",
      expect.objectContaining({ id: "save-conflict:/note.txt" }),
    );
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("needsSave reads the edit before the next render", async () => {
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      throw new Error(`unexpected ${command}`);
    });
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    expect(harness.result.needsSave()).toBe(false);
    harness.result.onChange("edit");
    expect(harness.result.needsSave()).toBe(true);
    harness.unmount();
  });

  it("makes an old conflict action inert after a path generation change", async () => {
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") return Promise.resolve(conflict());
      throw new Error(`unexpected ${command}`);
    });

    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/old.txt",
    });
    await settle(harness);
    harness.result.onChange("dirty");
    harness.flush();
    await harness.result.save();
    await settle(harness);
    const options = mocks.toastWarning.mock.calls[0]?.[1] as {
      action: { onClick: () => void };
    };

    harness.rerender({ path: "/new.txt" });
    options.action.onClick();
    await settle(harness);
    expect(
      mocks.invoke.mock.calls.filter(
        ([command]) => command === "fs_write_file",
      ),
    ).toHaveLength(1);
    harness.unmount();
  });
});

function writtenContents(): string[] {
  return mocks.invoke.mock.calls
    .filter(([command]) => command === "fs_write_file")
    .map(([, args]) => (args as { content: string }).content);
}

/** Disk holds `S`; the first write (of `X`) waits on `firstWrite`. */
async function editBackDuringWrite() {
  const firstWrite = deferred<ReturnType<typeof written>>();
  let writes = 0;
  mocks.invoke.mockImplementation((command: string) => {
    if (command === "fs_read_file") return Promise.resolve(text("S"));
    if (command === "fs_write_file") {
      writes += 1;
      return writes === 1 ? firstWrite.promise : Promise.resolve(written(3));
    }
    throw new Error(`unexpected ${command}`);
  });
  const harness = new HookHarness<HookProps, HookResult>(useDocument, {
    path: "/note.txt",
  });
  await settle(harness);
  harness.result.onChange("X");
  harness.flush();
  const first = harness.result.save();
  await settle(harness);
  harness.result.onChange("S");
  harness.flush();
  expect(harness.result.dirty).toBe(false);
  return { harness, first, firstWrite };
}

describe("a save while a write is in flight", () => {
  beforeEach(() => {
    mocks.autoSaveMode = "off";
    mocks.workspace = { kind: "local" };
    mocks.invoke.mockReset();
    mocks.notifySaved.mockReset();
    mocks.toastDismiss.mockReset();
    mocks.toastError.mockReset();
    mocks.toastWarning.mockReset();
  });

  it("Cmd+S after typing back to the saved text still writes it", async () => {
    const { harness, first, firstWrite } = await editBackDuringWrite();
    const shortcut = saveActiveEditor(harness.result);
    firstWrite.resolve(written(2));
    await first;
    await shortcut;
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
    await first;
    await trigger;
    await settle(harness);
    expect(writtenContents()).toEqual(["X", "S"]);
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });
});

describe("a failed write", () => {
  beforeEach(() => {
    mocks.autoSaveMode = "off";
    mocks.autoSaveDelay = 25;
    mocks.workspace = { kind: "local" };
    mocks.invoke.mockReset();
    mocks.notifySaved.mockReset();
    mocks.toastDismiss.mockReset();
    mocks.toastError.mockReset();
    mocks.toastWarning.mockReset();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  function failingWrites(outcomes: ("fail" | "ok")[]) {
    let writes = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        const outcome = outcomes[writes] ?? "ok";
        writes += 1;
        return outcome === "fail"
          ? Promise.reject(new Error("disk full"))
          : Promise.resolve(written(2 + writes));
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
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/dir/note.txt",
    });
    await settle(harness);
    harness.result.onChange("mine");
    harness.flush();
    await expect(harness.result.save()).resolves.toBe(false);
    await settle(harness);
    expect(mocks.toastError).toHaveBeenCalledWith("Couldn't save note.txt", {
      id: "save-error:/dir/note.txt",
      description: "Error: disk full",
    });
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("repeated failures reuse one toast, and a later save clears it", async () => {
    failingWrites(["fail", "fail", "ok"]);
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("mine");
    harness.flush();
    await harness.result.save();
    await harness.result.save();
    expect(mocks.toastError.mock.calls).toEqual([failureToast, failureToast]);
    expect(mocks.toastDismiss).not.toHaveBeenCalled();
    await expect(harness.result.save()).resolves.toBe(true);
    await settle(harness);
    expect(mocks.toastDismiss).toHaveBeenCalledWith("save-error:/note.txt");
    expect(harness.result.dirty).toBe(false);
    harness.unmount();
  });

  it("an afterDelay auto save that fails says so", async () => {
    vi.useFakeTimers();
    mocks.autoSaveMode = "afterDelay";
    failingWrites(["fail"]);
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("mine");
    harness.flush();
    vi.advanceTimersByTime(mocks.autoSaveDelay);
    await settle(harness);
    expect(mocks.toastError.mock.calls).toEqual([failureToast]);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });

  it("an Overwrite after a conflict that fails says so", async () => {
    let writes = 0;
    mocks.invoke.mockImplementation((command: string) => {
      if (command === "fs_read_file") return Promise.resolve(text("disk"));
      if (command === "fs_write_file") {
        writes += 1;
        return writes === 1
          ? Promise.resolve(conflict())
          : Promise.reject(new Error("disk full"));
      }
      throw new Error(`unexpected ${command}`);
    });
    const harness = new HookHarness<HookProps, HookResult>(useDocument, {
      path: "/note.txt",
    });
    await settle(harness);
    harness.result.onChange("mine");
    harness.flush();
    await harness.result.save();
    const options = mocks.toastWarning.mock.calls[0]?.[1] as {
      action: { onClick: () => void };
    };
    options.action.onClick();
    await settle(harness);
    expect(mocks.toastError.mock.calls).toEqual([failureToast]);
    expect(harness.result.dirty).toBe(true);
    harness.unmount();
  });
});
