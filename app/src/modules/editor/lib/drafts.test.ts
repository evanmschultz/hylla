// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  deviceDrafts,
  installDeviceDrafts,
  OLDER_EDITOR_PREFIX,
  startDeviceDrafts,
} from "@/lib/fieldDraft";
import { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import { setAsideKept } from "@/lib/setAside";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const toast = vi.hoisted(() => ({
  warning: vi.fn(),
  error: vi.fn(),
  dismiss: vi.fn(),
}));
vi.mock("sonner", () => ({ toast }));

import {
  baseOf,
  clearDraft,
  DRAFT_FLUSH_MS,
  flushEditorDrafts,
  listDraftPaths,
  listEditorAsides,
  readDraft,
  useDraftNotice,
  useEditorDraft,
  writeDraft,
} from "./drafts";

const PATH = "/w/hv-note.txt";
/** The box the store keeps the edits to `PATH` in. */
const BOX = `editor/${PATH}`;

// jsdom here exposes no window.localStorage; a Map-backed Storage stands in.
// It holds only what the editor keeps outside the store: the closed notice.
function memoryStorage(): Storage {
  const m = new Map<string, string>();
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, String(v)),
  };
}
let localStorage: Storage;
/** The recovery store the page's drafts are kept in. */
let recovery: MemoryRecoveryStore;

/** A page whose recovery store has opened, as the phone's has by the time a file opens. */
function openStore(): void {
  recovery = new MemoryRecoveryStore();
  recovery.epoch = 1;
  installDeviceDrafts(DeviceDrafts.loaded(recovery, 1));
}

type Props = {
  dirty: boolean;
  ready: boolean;
  disk: string | null;
  failed?: boolean;
  canApply?: boolean;
};

function mount(
  apply: (c: string) => void,
  initial: Props = { dirty: false, ready: true, disk: "disk\n" },
  enabled = true,
  path = PATH,
  auto = false,
) {
  return renderHook(
    (p: Props) =>
      useEditorDraft({
        enabled,
        auto,
        canApply: p.canApply,
        path,
        ready: p.ready,
        failed: p.failed ?? false,
        diskContent: p.disk,
        dirty: p.dirty,
        apply,
      }),
    { initialProps: initial },
  );
}

type NoticeOptions = {
  description: string;
  duration: number;
  closeButton: boolean;
  action: { onClick: () => void };
  onDismiss: () => void;
};

/** One launch of the app: the boot notice as it was raised, if it was. */
function launch(open: (path: string) => void = vi.fn()): NoticeOptions | null {
  toast.warning.mockClear();
  const { unmount } = renderHook(() => useDraftNotice(true, open));
  unmount();
  if (toast.warning.mock.calls.length === 0) return null;
  expect(toast.warning).toHaveBeenCalledTimes(1);
  return toast.warning.mock.calls[0][1] as NoticeOptions;
}

function hide() {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => "hidden",
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

/** What the store itself holds for `PATH`, once every write has answered. */
async function onDisk(): Promise<string | null> {
  // No act: a store's answer changes nothing these hooks render.
  await deviceDrafts().flush();
  const draft = recovery.body(BOX)?.draft;
  return typeof draft === "string" ? JSON.parse(draft).content : null;
}

beforeEach(() => {
  localStorage = memoryStorage();
  vi.stubGlobal("localStorage", localStorage);
  openStore();
});
afterEach(() => {
  // A hook left mounted still answers the next test's `hide()`, and would
  // write its own buffer into that test's store.
  cleanup();
  vi.unstubAllGlobals();
  installDeviceDrafts(null);
});

describe("editor aside recovery", () => {
  it.each([
    "",
    "  \n",
  ])("restores an older offer without losing current blank edit %j", async (blank) => {
    writeDraft(PATH, "older words");
    const apply = vi.fn();
    const { result, rerender, unmount } = mount(apply);
    act(() => result.current.note(blank));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    await act(async () => {
      result.current.restore();
      await flushEditorDrafts();
    });
    expect(apply).toHaveBeenLastCalledWith("older words");
    await deviceDrafts().flush();
    unmount();
    installDeviceDrafts(new DeviceDrafts(recovery));
    await deviceDrafts().load();
    const copy = listEditorAsides(PATH)?.find((aside) => aside.text === blank);
    expect(copy).toBeDefined();
    const restored = mount(apply);
    if (!copy) throw new Error("the blank recovery copy is missing");
    await act(async () => restored.result.current.restoreAside(copy.key));
    expect(apply).toHaveBeenLastCalledWith(blank);
    expect(readDraft(PATH)?.content).toBe(blank);
  });
  it.each([
    "",
    "  \n",
  ])("keeps new words and the older blank offer %j", async (blank) => {
    writeDraft(PATH, blank);
    const { result, rerender, unmount } = mount(vi.fn());
    act(() => result.current.note("new words"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    await act(async () => flushEditorDrafts());
    await deviceDrafts().flush();
    unmount();
    installDeviceDrafts(new DeviceDrafts(recovery));
    await deviceDrafts().load();
    expect(readDraft(PATH)?.content).toBe("new words");
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([blank]);
    const apply = vi.fn();
    const restored = mount(apply);
    const copy = listEditorAsides(PATH)?.[0];
    if (!copy) throw new Error("the older blank recovery copy is missing");
    await act(async () => restored.result.current.restoreAside(copy.key));
    expect(apply).toHaveBeenLastCalledWith(blank);
    expect(readDraft(PATH)?.content).toBe(blank);
  });
  it("drains preservation already started before unmount with the latest typing", async () => {
    writeDraft(PATH, "older offer");
    await deviceDrafts().flush();
    const apply = vi.fn();
    const { result, rerender, unmount } = mount(apply);
    act(() => result.current.note("first typing"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    recovery.holdIf = (key) => key !== BOX;
    act(() => hide());
    act(() => result.current.note("last typing before close"));
    unmount();
    let drained = false;
    const drain = flushEditorDrafts().then(() => {
      drained = true;
    });
    await Promise.resolve();
    await Promise.resolve();
    const drainedWhileHeld = drained;
    recovery.holdIf = null;
    recovery.answerHeld();
    await drain;
    await deviceDrafts().flush();
    installDeviceDrafts(new DeviceDrafts(recovery));
    await deviceDrafts().load();
    expect(readDraft(PATH)?.content).toBe("last typing before close");
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([
      "older offer",
    ]);
    expect(drainedWhileHeld).toBe(false);
    expect(apply).not.toHaveBeenCalled();
  });

  it("finishes the captured file without reading the next file's buffer", async () => {
    const other = "/w/other.txt";
    writeDraft(PATH, "older offer");
    await deviceDrafts().flush();
    const apply = vi.fn();
    const hook = renderHook(
      ({ path, dirty }) =>
        useEditorDraft({
          enabled: true,
          path,
          dirty,
          ready: true,
          failed: false,
          diskContent: "disk\n",
          apply,
        }),
      { initialProps: { path: PATH, dirty: false } },
    );
    act(() => hook.result.current.note("first file typing"));
    hook.rerender({ path: PATH, dirty: true });
    recovery.holdIf = (key) => key !== BOX;
    act(() => hide());
    hook.rerender({ path: other, dirty: false });
    act(() => hook.result.current.note("second file typing"));
    hook.rerender({ path: other, dirty: true });
    recovery.holdIf = null;
    recovery.answerHeld();
    await act(async () => flushEditorDrafts());
    await deviceDrafts().flush();
    hook.unmount();
    installDeviceDrafts(new DeviceDrafts(recovery));
    await deviceDrafts().load();
    expect(readDraft(PATH)?.content).toBe("first file typing");
    expect(readDraft(other)?.content).toBe("second file typing");
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([
      "older offer",
    ]);
    expect(listEditorAsides(other)).toEqual([]);
    expect(apply).not.toHaveBeenCalled();
  });

  it.each([
    "primary offer",
    "",
    "  \n",
  ])("keeps an outstanding primary offer %j when restoring an aside before typing", async (primary) => {
    writeDraft(PATH, primary);
    const key = await setAsideKept(
      deviceDrafts(),
      BOX,
      "aside words",
      "box-text",
    );
    const apply = vi.fn();
    const { result } = mount(apply);
    await act(async () => result.current.restoreAside(key!));
    expect(apply).toHaveBeenLastCalledWith("aside words");
    expect(readDraft(PATH)?.base).toBeUndefined();
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([
      "aside words",
      primary,
    ]);
    cleanup();
    installDeviceDrafts(new DeviceDrafts(recovery));
    await deviceDrafts().load();
    expect(readDraft(PATH)?.content).toBe("aside words");
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([
      "aside words",
      primary,
    ]);
  });

  it("leaves the offer and typing intact when preservation is rejected", async () => {
    writeDraft(PATH, "primary offer");
    const key = await setAsideKept(
      deviceDrafts(),
      BOX,
      "aside words",
      "box-text",
    );
    const apply = vi.fn();
    const { result, rerender } = mount(apply);
    act(() => result.current.note("latest typing"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    recovery.failWith = new Error("disk full");
    await act(async () => {
      await expect(result.current.restoreAside(key!)).rejects.toThrow(
        "disk full",
      );
    });
    expect(apply).not.toHaveBeenCalled();
    expect(result.current.offer?.content).toBe("primary offer");
    expect(readDraft(PATH)?.content).toBe("primary offer");
    recovery.failWith = null;
    await act(async () => flushEditorDrafts());
    expect(readDraft(PATH)?.content).toBe("latest typing");
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([
      "aside words",
      "primary offer",
    ]);
  });
});

describe("editor drafts: a dirty buffer is never silently lost", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    toast.warning.mockClear();
    toast.error.mockClear();
  });
  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      get: () => "visible",
    });
  });

  it("keeps the dirty buffer when the app is backgrounded before the debounce", async () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("disk\nedited"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    expect(readDraft(PATH)).toBeNull();
    act(() => hide());
    expect(readDraft(PATH)?.content).toBe("disk\nedited");
    // On this device's disk, where a kill after the answer cannot take it.
    expect(await onDisk()).toBe("disk\nedited");
  });

  it("writes the draft after the debounce while dirty", async () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => vi.advanceTimersByTime(DRAFT_FLUSH_MS));
    expect(readDraft(PATH)?.content).toBe("x");
    expect(await onDisk()).toBe("x");
  });

  it("clears the draft once the buffer is saved clean", async () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => hide());
    expect(readDraft(PATH)).not.toBeNull();
    rerender({ dirty: false, ready: true, disk: "disk\n" });
    expect(readDraft(PATH)).toBeNull();
    expect(await onDisk()).toBeNull();
    expect(recovery.records.has(BOX)).toBe(false);
  });

  it("on relaunch offers the kept draft and restore applies it to the buffer", async () => {
    writeDraft(PATH, "kept edit");
    const apply = vi.fn();
    const { result } = mount(apply);
    expect(result.current.offer?.content).toBe("kept edit");
    // Offered but unanswered: the draft must survive another kill.
    expect(await onDisk()).toBe("kept edit");
    act(() => result.current.restore());
    expect(apply).toHaveBeenCalledWith("kept edit");
    expect(result.current.offer).toBeNull();
  });

  it("discard removes the kept draft", async () => {
    writeDraft(PATH, "kept edit");
    const { result } = mount(vi.fn());
    act(() => result.current.discard());
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH)).toBeNull();
    expect(await onDisk()).toBeNull();
  });

  it("an offer over nothing typed says nothing of typing", () => {
    writeDraft(PATH, "kept edit");
    const { result } = mount(vi.fn());
    expect(result.current.offer?.content).toBe("kept edit");
    expect(result.current.typedSince).toBe(false);
  });

  it("an offer over typing says so until Discard, which keeps the typing", async () => {
    writeDraft(PATH, "kept edit");
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("disk\ntyped"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    expect(result.current.typedSince).toBe(true);
    act(() => result.current.discard());
    expect(result.current.offer).toBeNull();
    expect(result.current.typedSince).toBe(false);
    expect(await onDisk()).toBe("disk\ntyped");
  });

  it("an offer over typing says so until Restore puts the older edits back", async () => {
    writeDraft(PATH, "kept edit");
    const apply = vi.fn();
    const { result, rerender } = mount(apply);
    act(() => result.current.note("disk\ntyped"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    expect(result.current.typedSince).toBe(true);
    await act(async () => {
      result.current.restore();
      await flushEditorDrafts();
    });
    expect(result.current.typedSince).toBe(false);
    expect(apply).toHaveBeenCalledWith("kept edit");
  });

  it("a draft equal to the disk text is dropped without an offer", async () => {
    writeDraft(PATH, "disk\n");
    const { result } = mount(vi.fn());
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH)).toBeNull();
    expect(await onDisk()).toBeNull();
  });

  it("a disabled hook keeps nothing, at a quit either", async () => {
    const { result, rerender } = mount(
      vi.fn(),
      { dirty: false, ready: true, disk: "d" },
      false,
    );
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "d" });
    act(() => hide());
    act(() => {
      void flushEditorDrafts();
    });
    expect(listDraftPaths()).toEqual([]);
    await deviceDrafts().flush();
    expect(recovery.records.size).toBe(0);
  });

  it("a store that refuses the write is said short, its raw error logged", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const thrown = new Error(
      "write /drafts/x.json.tmp: No space left on device",
    );
    recovery.failWith = thrown;
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => hide());
    await deviceDrafts().flush();
    expect(toast.error).toHaveBeenCalledTimes(1);
    const [title, opts] = toast.error.mock.calls[0];
    expect(title).toBe("Edits not kept");
    // What to do, in plain words; never the store's own text.
    expect(opts.description).toBe("Save before leaving.");
    expect(opts.description).not.toContain("No space");
    // The raw error goes to the log, where a bug report can find it.
    expect(logged).toHaveBeenCalledWith(
      expect.any(String),
      expect.objectContaining({ message: thrown.message }),
    );
    logged.mockRestore();
  });

  it("an edit made while the store is still opening is said not kept, never dropped quietly", () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    installDeviceDrafts(new DeviceDrafts(recovery));
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => hide());
    expect(toast.error).toHaveBeenCalledTimes(1);
    expect(toast.error.mock.calls[0][0]).toBe("Edits not kept");
    expect(logged).toHaveBeenCalledWith(
      expect.any(String),
      expect.objectContaining({
        message: expect.stringContaining("still opening"),
      }),
    );
    logged.mockRestore();
  });

  it("boot notice names every file holding a kept draft", () => {
    writeDraft("/w/a.txt", "1");
    writeDraft("/w/b.md", "2");
    const open = vi.fn();
    renderHook(() => useDraftNotice(true, open));
    expect(toast.warning).toHaveBeenCalledTimes(1);
    const [title, opts] = toast.warning.mock.calls[0];
    expect(title).toBe("Unsaved edits kept");
    expect(opts.description).toBe("a.txt, b.md");
    opts.action.onClick();
    expect(open).toHaveBeenCalledWith("/w/a.txt");
    // It sits over the footer's Save button, so it must not stay forever.
    expect(Number.isFinite(opts.duration)).toBe(true);
    expect(opts.closeButton).toBe(true);
  });

  it("answering a file's restore banner retires the boot notice", () => {
    writeDraft(PATH, "kept edit");
    const { result } = mount(vi.fn());
    toast.dismiss.mockClear();
    act(() => result.current.restore());
    expect(toast.dismiss).toHaveBeenCalledWith("editor-drafts");
    writeDraft(PATH, "kept again");
    const second = mount(vi.fn());
    toast.dismiss.mockClear();
    act(() => second.result.current.discard());
    expect(toast.dismiss).toHaveBeenCalledWith("editor-drafts");
  });
});

describe("a quit keeps a recovery copy of every unsaved file", () => {
  const OTHER = "/w/other.md";

  beforeEach(() => {
    vi.useFakeTimers();
    toast.error.mockClear();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("keeps every dirty buffer at once, before the keystroke pause ends", async () => {
    const DISK = { dirty: false, ready: true, disk: "disk\n" };
    const a = mount(vi.fn());
    const b = mount(vi.fn(), DISK, true, OTHER);
    act(() => a.result.current.note("a edited"));
    act(() => b.result.current.note("b edited"));
    a.rerender({ ...DISK, dirty: true });
    b.rerender({ ...DISK, dirty: true });
    expect(listDraftPaths()).toEqual([]);
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)?.content).toBe("a edited");
    expect(readDraft(OTHER)?.content).toBe("b edited");
    expect(await onDisk()).toBe("a edited");
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("keeps nothing for a file with no unsaved changes, and drops its old copy", async () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)?.content).toBe("x");
    // Typed back to the disk text: nothing is unsaved any more.
    act(() => result.current.note("disk\n"));
    rerender({ dirty: false, ready: true, disk: "disk\n" });
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)).toBeNull();
    expect(await onDisk()).toBeNull();
  });

  it("keeps nothing for a file never edited", async () => {
    mount(vi.fn());
    act(() => {
      void flushEditorDrafts();
    });
    expect(listDraftPaths()).toEqual([]);
    await deviceDrafts().flush();
    expect(recovery.records.size).toBe(0);
  });

  it("no longer reaches a file that was closed", () => {
    const { result, rerender, unmount } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    unmount();
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)).toBeNull();
  });
});

describe("a launch puts a kept copy back as unsaved changes, unasked", () => {
  const READY = { dirty: false, ready: true, disk: "disk\n" };

  /** A copy the last quit kept, of edits made on the text still on disk. */
  const keep = () => writeDraft(PATH, "kept edit", baseOf(READY.disk));

  /** As the editor's change path does: text put into the buffer is noted. */
  function mountNoting(initial: Props) {
    let note: (content: string) => void = () => {};
    const hook = mount((c) => note(c), initial, true, PATH, true);
    note = (c) => hook.result.current.note(c);
    return hook;
  }

  beforeEach(() => {
    vi.useFakeTimers();
    toast.dismiss.mockClear();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("applies the kept text with no offer, and keeps the copy", async () => {
    keep();
    const apply = vi.fn();
    const { result } = mount(apply, READY, true, PATH, true);
    expect(apply).toHaveBeenCalledExactlyOnceWith("kept edit");
    expect(result.current.offer).toBeNull();
    // Still unsaved, so still kept: only a save or a revert drops it.
    expect(readDraft(PATH)?.content).toBe("kept edit");
    expect(await onDisk()).toBe("kept edit");
  });

  it("waits for the editor before it applies, and shows no offer meanwhile", () => {
    keep();
    const apply = vi.fn();
    const { result, rerender } = mount(
      apply,
      { ...READY, canApply: false },
      true,
      PATH,
      true,
    );
    expect(apply).not.toHaveBeenCalled();
    expect(result.current.offer).toBeNull();
    // Unapplied, the copy is not written over by a quit.
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)?.content).toBe("kept edit");
    rerender({ ...READY, canApply: true });
    expect(apply).toHaveBeenCalledExactlyOnceWith("kept edit");
  });

  it("keeps the copy through a quit that comes before the file reads as unsaved", () => {
    keep();
    const hook = mountNoting({ ...READY, canApply: false });
    // Applied, and the file still reads as saved until the next render.
    hook.rerender({ ...READY, canApply: true });
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)?.content).toBe("kept edit");
  });

  it("drops the copy once the restored text is saved", async () => {
    keep();
    const hook = mountNoting({ ...READY, canApply: false });
    hook.rerender({ ...READY, canApply: true });
    hook.rerender({ ...READY, canApply: true, dirty: true });
    expect(readDraft(PATH)?.content).toBe("kept edit");
    hook.rerender({ ...READY, canApply: true, disk: "kept edit" });
    expect(readDraft(PATH)).toBeNull();
    expect(await onDisk()).toBeNull();
  });

  it("still offers when the file cannot be read: there is no text to put it into", () => {
    writeDraft(PATH, "kept edit");
    const apply = vi.fn();
    const { result } = mount(
      apply,
      { dirty: false, ready: false, failed: true, disk: null },
      true,
      PATH,
      true,
    );
    expect(apply).not.toHaveBeenCalled();
    expect(result.current.offer?.content).toBe("kept edit");
  });

  it("leaves the boot notice up for the other files it names", () => {
    keep();
    const apply = vi.fn();
    mount(apply, READY, true, PATH, true);
    expect(apply).toHaveBeenCalledOnce();
    expect(toast.dismiss).not.toHaveBeenCalled();
  });

  it("keeps the base of a restored copy, so the next launch restores it too", () => {
    keep();
    const hook = mountNoting({ ...READY, canApply: false });
    hook.rerender({ ...READY, canApply: true });
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)?.base).toBe(baseOf(READY.disk));
  });

  it("offers the copy, unapplied, when the file changed on disk since it was kept", () => {
    keep();
    const apply = vi.fn();
    const { result } = mount(
      apply,
      { ...READY, disk: "changed by another program\n" },
      true,
      PATH,
      true,
    );
    // Nothing goes into the buffer, so no auto save can write over the file.
    expect(apply).not.toHaveBeenCalled();
    expect(result.current.offer?.content).toBe("kept edit");
    // Awaiting the choice, the copy is not written over by a quit.
    act(() => {
      void flushEditorDrafts();
    });
    expect(readDraft(PATH)?.content).toBe("kept edit");
    act(() => result.current.restore());
    expect(apply).toHaveBeenCalledExactlyOnceWith("kept edit");
  });

  it("offers a copy that names no base: what it was made on is not known", () => {
    writeDraft(PATH, "kept edit");
    const apply = vi.fn();
    const { result } = mount(apply, READY, true, PATH, true);
    expect(apply).not.toHaveBeenCalled();
    expect(result.current.offer?.content).toBe("kept edit");
  });
});

describe("a store still opening", () => {
  // The phone asks for its drafts before its store has opened; a file shown
  // meanwhile is offered its kept edits as soon as the store answers.
  it("are offered for a file shown before the store opened, once it has", async () => {
    await recovery.recoveryWrite({
      key: BOX,
      generation: { epoch: 1, seq: 1 },
      body: { draft: JSON.stringify({ content: "kept edit", savedAt: 1 }) },
    });
    const drafts = new DeviceDrafts(recovery);
    installDeviceDrafts(drafts);
    const { result } = mount(vi.fn());
    expect(result.current.offer).toBeNull();
    await act(() => drafts.load());
    expect(result.current.offer?.content).toBe("kept edit");
  });

  it("offers, and does not put back unasked, a copy found after this launch's typing", async () => {
    await recovery.recoveryWrite({
      key: BOX,
      generation: { epoch: 1, seq: 1 },
      body: {
        draft: JSON.stringify({
          content: "kept edit",
          savedAt: 1,
          base: baseOf("disk\n"),
        }),
      },
    });
    const drafts = new DeviceDrafts(recovery);
    installDeviceDrafts(drafts);
    const apply = vi.fn();
    const { result } = mount(
      apply,
      { dirty: false, ready: true, disk: "disk\n" },
      true,
      PATH,
      true,
    );
    act(() => result.current.note("typed first"));
    await act(() => drafts.load());
    expect(apply).not.toHaveBeenCalled();
    expect(result.current.offer?.content).toBe("kept edit");
  });
});

describe("edits an older version kept in the web view's storage", () => {
  beforeEach(() => {
    toast.warning.mockClear();
    toast.error.mockClear();
  });

  it("move into the store, are offered and named at boot, and leave the web view's storage", async () => {
    const kept = JSON.stringify({
      content: "kept by the old build",
      savedAt: 5,
    });
    localStorage.setItem(OLDER_EDITOR_PREFIX + PATH, kept);
    localStorage.setItem("hylla:unrelated", "stays");
    const store = new MemoryRecoveryStore();
    const drafts = startDeviceDrafts(store, () => localStorage);
    recovery = store;
    await act(() => drafts.load());
    expect(await drafts.moved()).toEqual([]);

    expect(store.body(BOX)).toEqual({ draft: kept });
    expect(localStorage.getItem(OLDER_EDITOR_PREFIX + PATH)).toBeNull();
    expect(localStorage.getItem("hylla:unrelated")).toBe("stays");
    const { result } = mount(vi.fn());
    expect(result.current.offer).toEqual({
      content: "kept by the old build",
      savedAt: 5,
    });
    expect(launch()?.description).toBe("hv-note.txt");
  });

  it("stay where they were when the store cannot take them", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const kept = JSON.stringify({
      content: "kept by the old build",
      savedAt: 5,
    });
    localStorage.setItem(OLDER_EDITOR_PREFIX + PATH, kept);
    const store = new MemoryRecoveryStore();
    store.failWith = new Error("disk full");
    const drafts = startDeviceDrafts(store, () => localStorage);
    await act(() => drafts.load());
    const problems = await drafts.moved();
    expect(problems.map((p) => p.key)).toEqual([BOX]);
    expect(localStorage.getItem(OLDER_EDITOR_PREFIX + PATH)).toBe(kept);
    logged.mockRestore();
  });
});

describe("a kept draft whose file is gone is never stuck", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-10-05T09:00:00Z"));
    toast.warning.mockClear();
    toast.dismiss.mockClear();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("is offered when its file cannot be read, and discard deletes it", async () => {
    writeDraft(PATH, "kept edit");
    const { result } = mount(vi.fn(), {
      dirty: false,
      ready: false,
      failed: true,
      disk: null,
    });
    expect(result.current.offer?.content).toBe("kept edit");
    // Offered but unanswered: it survives another kill.
    expect(await onDisk()).toBe("kept edit");
    act(() => result.current.discard());
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH)).toBeNull();
    expect(await onDisk()).toBeNull();
    expect(launch()).toBeNull();
  });

  it("an offer made while unreadable ends once the file reads back as the draft", () => {
    writeDraft(PATH, "kept edit");
    const { result, rerender } = mount(vi.fn(), {
      dirty: false,
      ready: false,
      failed: true,
      disk: null,
    });
    expect(result.current.offer?.content).toBe("kept edit");
    rerender({ dirty: false, ready: true, failed: false, disk: "kept edit" });
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH)).toBeNull();
  });

  it("is not offered while its file is still loading", () => {
    writeDraft(PATH, "kept edit");
    const { result } = mount(vi.fn(), {
      dirty: false,
      ready: false,
      failed: false,
      disk: null,
    });
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH)?.content).toBe("kept edit");
  });

  it("closing the boot notice keeps it closed on every later launch", () => {
    writeDraft("/w/gone.txt", "kept edit");
    const first = launch();
    expect(first?.description).toBe("gone.txt");
    // A person closing the notice, by its close button or a swipe.
    first?.onDismiss();
    expect(launch()).toBeNull();
    expect(launch()).toBeNull();
    // Closing the reminder is not discarding the edits.
    expect(readDraft("/w/gone.txt")?.content).toBe("kept edit");
  });

  it("an edit kept after the close brings the notice back, for that file", () => {
    writeDraft("/w/a.txt", "1");
    writeDraft("/w/b.md", "2");
    launch()?.onDismiss();
    vi.setSystemTime(new Date("2026-10-05T10:00:00Z"));
    writeDraft("/w/a.txt", "1 more");
    const open = vi.fn();
    const again = launch(open);
    expect(again?.description).toBe("a.txt");
    again?.action.onClick();
    expect(open).toHaveBeenCalledWith("/w/a.txt");
  });

  it("answering one file's draft takes the notice down without closing it for the others", () => {
    writeDraft("/w/a.txt", "1");
    writeDraft("/w/b.md", "2");
    const shown = launch();
    expect(shown?.description).toBe("a.txt, b.md");
    const editor = mount(
      vi.fn(),
      { dirty: false, ready: false, failed: true, disk: null },
      true,
      "/w/a.txt",
    );
    act(() => editor.result.current.discard());
    expect(toast.dismiss).toHaveBeenCalledWith("editor-drafts");
    // Sonner reports a programmatic dismiss through the same callback.
    shown?.onDismiss();
    expect(launch()?.description).toBe("b.md");
  });

  it("a closed notice's record does not outlive the drafts it named", () => {
    writeDraft("/w/a.txt", "1");
    launch()?.onDismiss();
    clearDraft("/w/a.txt");
    expect(launch()).toBeNull();
    // No draft is listed, and the record is gone from the web view's storage.
    expect(listDraftPaths()).toEqual([]);
    expect(localStorage.length).toBe(0);
  });
});
