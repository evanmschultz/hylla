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

type Props = { dirty: boolean; ready: boolean; disk: string | null };

function mount(
  apply: (c: string) => void,
  initial: Props = { dirty: false, ready: true, disk: "disk\n" },
  enabled = true,
) {
  return renderHook(
    (p: Props) =>
      useEditorDraft({
        enabled,
        path: PATH,
        ready: p.ready,
        diskContent: p.disk,
        dirty: p.dirty,
        apply,
        storage: localStorage,
      }),
    { initialProps: initial },
  );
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
