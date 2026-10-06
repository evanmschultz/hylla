// @vitest-environment jsdom

import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const toast = vi.hoisted(() => ({
  warning: vi.fn(),
  error: vi.fn(),
  dismiss: vi.fn(),
}));
vi.mock("sonner", () => ({ toast }));

import {
  clearDraft,
  DRAFT_FLUSH_MS,
  listDraftPaths,
  readDraft,
  useDraftNotice,
  useEditorDraft,
  writeDraft,
} from "./drafts";

const PATH = "/w/hv-note.txt";

// jsdom here exposes no window.localStorage; a Map-backed Storage stands in.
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
const localStorage = memoryStorage();

type Props = {
  dirty: boolean;
  ready: boolean;
  disk: string | null;
  failed?: boolean;
};

function mount(
  apply: (c: string) => void,
  initial: Props = { dirty: false, ready: true, disk: "disk\n" },
  enabled = true,
  path = PATH,
) {
  return renderHook(
    (p: Props) =>
      useEditorDraft({
        enabled,
        path,
        ready: p.ready,
        failed: p.failed ?? false,
        diskContent: p.disk,
        dirty: p.dirty,
        apply,
        storage: localStorage,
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
  const { unmount } = renderHook(() =>
    useDraftNotice(true, open, localStorage),
  );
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

describe("phone editor drafts: a dirty buffer is never silently lost", () => {
  beforeEach(() => {
    localStorage.clear();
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

  it("keeps the dirty buffer when the app is backgrounded before the debounce", () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("disk\nedited"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    expect(readDraft(PATH, localStorage)).toBeNull();
    act(() => hide());
    expect(readDraft(PATH, localStorage)?.content).toBe("disk\nedited");
  });

  it("writes the draft after the debounce while dirty", () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => vi.advanceTimersByTime(DRAFT_FLUSH_MS));
    expect(readDraft(PATH, localStorage)?.content).toBe("x");
  });

  it("clears the draft once the buffer is saved clean", () => {
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "disk\n" });
    act(() => hide());
    expect(readDraft(PATH, localStorage)).not.toBeNull();
    rerender({ dirty: false, ready: true, disk: "disk\n" });
    expect(readDraft(PATH, localStorage)).toBeNull();
  });

  it("on relaunch offers the kept draft and restore applies it to the buffer", () => {
    writeDraft(PATH, "kept edit", localStorage);
    const apply = vi.fn();
    const { result } = mount(apply);
    expect(result.current.offer?.content).toBe("kept edit");
    // Offered but unanswered: the draft must survive another kill.
    expect(readDraft(PATH, localStorage)?.content).toBe("kept edit");
    act(() => result.current.restore());
    expect(apply).toHaveBeenCalledWith("kept edit");
    expect(result.current.offer).toBeNull();
  });

  it("discard removes the kept draft", () => {
    writeDraft(PATH, "kept edit", localStorage);
    const { result } = mount(vi.fn());
    act(() => result.current.discard());
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH, localStorage)).toBeNull();
  });

  it("a draft equal to the disk text is dropped without an offer", () => {
    writeDraft(PATH, "disk\n", localStorage);
    const { result } = mount(vi.fn());
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH, localStorage)).toBeNull();
  });

  it("desktop control: disabled hook keeps nothing", () => {
    const { result, rerender } = mount(
      vi.fn(),
      { dirty: false, ready: true, disk: "d" },
      false,
    );
    act(() => result.current.note("x"));
    rerender({ dirty: true, ready: true, disk: "d" });
    act(() => hide());
    expect(listDraftPaths(localStorage)).toEqual([]);
  });

  it.each([
    [
      new DOMException("The quota has been exceeded.", "QuotaExceededError"),
      "Save before leaving. Storage is full.",
    ],
    [
      new DOMException("The operation is insecure.", "SecurityError"),
      "Save before leaving. Storage is off.",
    ],
    [new TypeError("x is not a function"), "Save before leaving."],
  ])("a storage failure (%s) is surfaced short, its raw error logged", (thrown, said) => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const failing = {
      ...localStorage,
      getItem: () => null,
      removeItem: () => {},
      setItem: () => {
        throw thrown;
      },
    } as unknown as Storage;
    const { result, rerender } = renderHook(
      (p: { dirty: boolean }) =>
        useEditorDraft({
          enabled: true,
          path: PATH,
          ready: true,
          failed: false,
          diskContent: "d",
          dirty: p.dirty,
          apply: vi.fn(),
          storage: failing,
        }),
      { initialProps: { dirty: false } },
    );
    act(() => result.current.note("x"));
    rerender({ dirty: true });
    act(() => hide());
    expect(toast.error).toHaveBeenCalledTimes(1);
    const [title, opts] = toast.error.mock.calls[0];
    expect(title).toBe("Edits not kept");
    // What to do, then why in plain words; never the error's own text.
    expect(opts.description).toBe(said);
    expect(opts.description).not.toContain(thrown.message);
    expect(opts.description).not.toContain(thrown.name);
    // The raw error goes to the log, where a bug report can find it.
    expect(logged).toHaveBeenCalledWith(expect.any(String), thrown);
    logged.mockRestore();
  });

  it("boot notice names every file holding a kept draft", () => {
    writeDraft("/w/a.txt", "1", localStorage);
    writeDraft("/w/b.md", "2", localStorage);
    const open = vi.fn();
    renderHook(() => useDraftNotice(true, open, localStorage));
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
    writeDraft(PATH, "kept edit", localStorage);
    const { result } = mount(vi.fn());
    toast.dismiss.mockClear();
    act(() => result.current.restore());
    expect(toast.dismiss).toHaveBeenCalledWith("editor-drafts");
    writeDraft(PATH, "kept again", localStorage);
    const second = mount(vi.fn());
    toast.dismiss.mockClear();
    act(() => second.result.current.discard());
    expect(toast.dismiss).toHaveBeenCalledWith("editor-drafts");
  });
});

describe("a kept draft whose file is gone is never stuck", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-10-05T09:00:00Z"));
    toast.warning.mockClear();
    toast.dismiss.mockClear();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("is offered when its file cannot be read, and discard deletes it", () => {
    writeDraft(PATH, "kept edit", localStorage);
    const { result } = mount(vi.fn(), {
      dirty: false,
      ready: false,
      failed: true,
      disk: null,
    });
    expect(result.current.offer?.content).toBe("kept edit");
    // Offered but unanswered: it survives another kill.
    expect(readDraft(PATH, localStorage)?.content).toBe("kept edit");
    act(() => result.current.discard());
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH, localStorage)).toBeNull();
    expect(launch()).toBeNull();
  });

  it("an offer made while unreadable ends once the file reads back as the draft", () => {
    writeDraft(PATH, "kept edit", localStorage);
    const { result, rerender } = mount(vi.fn(), {
      dirty: false,
      ready: false,
      failed: true,
      disk: null,
    });
    expect(result.current.offer?.content).toBe("kept edit");
    rerender({ dirty: false, ready: true, failed: false, disk: "kept edit" });
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH, localStorage)).toBeNull();
  });

  it("is not offered while its file is still loading", () => {
    writeDraft(PATH, "kept edit", localStorage);
    const { result } = mount(vi.fn(), {
      dirty: false,
      ready: false,
      failed: false,
      disk: null,
    });
    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH, localStorage)?.content).toBe("kept edit");
  });

  it("closing the boot notice keeps it closed on every later launch", () => {
    writeDraft("/w/gone.txt", "kept edit", localStorage);
    const first = launch();
    expect(first?.description).toBe("gone.txt");
    // A person closing the notice, by its close button or a swipe.
    first?.onDismiss();
    expect(launch()).toBeNull();
    expect(launch()).toBeNull();
    // Closing the reminder is not discarding the edits.
    expect(readDraft("/w/gone.txt", localStorage)?.content).toBe("kept edit");
  });

  it("an edit kept after the close brings the notice back, for that file", () => {
    writeDraft("/w/a.txt", "1", localStorage);
    writeDraft("/w/b.md", "2", localStorage);
    launch()?.onDismiss();
    vi.setSystemTime(new Date("2026-10-05T10:00:00Z"));
    writeDraft("/w/a.txt", "1 more", localStorage);
    const open = vi.fn();
    const again = launch(open);
    expect(again?.description).toBe("a.txt");
    again?.action.onClick();
    expect(open).toHaveBeenCalledWith("/w/a.txt");
  });

  it("answering one file's draft takes the notice down without closing it for the others", () => {
    writeDraft("/w/a.txt", "1", localStorage);
    writeDraft("/w/b.md", "2", localStorage);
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
    writeDraft("/w/a.txt", "1", localStorage);
    launch()?.onDismiss();
    clearDraft("/w/a.txt", localStorage);
    expect(launch()).toBeNull();
    // Only drafts are left under the drafts' prefix, and the record is gone.
    expect(listDraftPaths(localStorage)).toEqual([]);
    expect(localStorage.length).toBe(0);
  });
});
