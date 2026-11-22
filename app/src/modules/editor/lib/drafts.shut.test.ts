// @vitest-environment jsdom

import { keptBefore, SHUT } from "@/features/kanban/shutStore.test-support";
import { deviceDrafts, installDeviceDrafts } from "@/lib/fieldDraft";
import type { MemoryRecoveryStore } from "@/lib/fieldDraft.test-support";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const toast = vi.hoisted(() => ({
  warning: vi.fn(),
  error: vi.fn(),
  dismiss: vi.fn(),
}));
vi.mock("sonner", () => ({ toast }));

import {
  flushEditorDrafts,
  listEditorAsides,
  readDraft,
  useEditorDraft,
  writeDraft,
} from "./drafts";

/**
 * A file opened and typed into while this device's drafts are shut (still
 * opening, or not opened until "Try again"), which then open: neither what
 * was typed nor the edits kept from before is lost or overwritten unseen.
 */

const PATH = "/w/hv-note.txt";
const BOX = `editor/${PATH}`;
const DISK = "disk\n";

type Props = { dirty: boolean };

function mount(apply: (c: string) => void) {
  return renderHook(
    (p: Props) =>
      useEditorDraft({
        enabled: true,
        path: PATH,
        ready: true,
        failed: false,
        diskContent: DISK,
        dirty: p.dirty,
        apply,
      }),
    { initialProps: { dirty: false } },
  );
}

function hide(): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => "hidden",
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

/** The edits the store itself holds for the file, once every write answered. */
async function onDisk(store: MemoryRecoveryStore): Promise<string | null> {
  await deviceDrafts().flush();
  const draft = store.body(BOX)?.draft;
  return typeof draft === "string" ? JSON.parse(draft).content : null;
}

beforeEach(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => "visible",
  });
  vi.restoreAllMocks();
});

describe.each(SHUT)("an editor's drafts that %s", (_, shut) => {
  it("keep what was typed meanwhile as soon as they open, when no older edits were kept", async () => {
    const store = await keptBefore(() => {});
    const open = await shut(store);
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("typed while shut"));
    rerender({ dirty: true });
    act(() => hide());
    expect(store.body(BOX)).toBeUndefined();

    await open();

    expect(result.current.offer).toBeNull();
    expect(readDraft(PATH)?.content).toBe("typed while shut");
    expect(await onDisk(store)).toBe("typed while shut");
  });

  it("offer the older edits and never write what was typed over them", async () => {
    const store = await keptBefore(() => writeDraft(PATH, "older edits"));
    const open = await shut(store);
    const apply = vi.fn();
    const { result, rerender } = mount(apply);
    act(() => result.current.note("typed while shut"));
    rerender({ dirty: true });
    act(() => hide());

    await open();

    expect(result.current.offer?.content).toBe("older edits");
    // Nothing replaced what is on screen.
    expect(apply).not.toHaveBeenCalled();
    act(() => result.current.note("typed while shut, and more"));
    act(() => hide());
    await act(async () => {
      await Promise.all([flushEditorDrafts(), flushEditorDrafts()]);
    });
    expect(readDraft(PATH)?.content).toBe("typed while shut, and more");
    expect(listEditorAsides(PATH)?.map((aside) => aside.text)).toEqual([
      "older edits",
    ]);
    const aside = result.current.asides?.[0];
    expect(aside).toBeDefined();
    await act(async () => result.current.restoreAside(aside!.key));
    expect(apply).toHaveBeenLastCalledWith("older edits");
    expect(listEditorAsides(PATH)?.map((copy) => copy.text)).toEqual([
      "older edits",
      "typed while shut, and more",
    ]);
    await act(async () => result.current.discardAside(aside!.key));
    expect(listEditorAsides(PATH)?.map((copy) => copy.text)).toEqual([
      "typed while shut, and more",
    ]);
  });

  it("say what was typed meanwhile is at stake while the older edits wait", async () => {
    const store = await keptBefore(() => writeDraft(PATH, "older edits"));
    const open = await shut(store);
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("typed while shut"));
    rerender({ dirty: true });
    expect(result.current.typedSince).toBe(false);

    await open();

    expect(result.current.offer?.content).toBe("older edits");
    expect(result.current.typedSince).toBe(true);
  });

  it("keep what was typed meanwhile when the older edits are discarded", async () => {
    const store = await keptBefore(() => writeDraft(PATH, "older edits"));
    const open = await shut(store);
    const { result, rerender } = mount(vi.fn());
    act(() => result.current.note("typed while shut"));
    rerender({ dirty: true });
    await open();
    expect(result.current.offer?.content).toBe("older edits");

    act(() => result.current.discard());

    expect(result.current.offer).toBeNull();
    expect(await onDisk(store)).toBe("typed while shut");
  });
});
