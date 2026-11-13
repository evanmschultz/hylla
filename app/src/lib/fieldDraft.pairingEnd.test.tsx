// @vitest-environment jsdom

/**
 * What the phone keeps of the text typed and not sent once its pairing ends:
 * nothing (the developer's sign-out ruling). Every box of the recovery store
 * goes, every older copy in the web view's storage goes, and no save still on
 * its way, or armed to run, writes any of it back.
 *
 * The scans read every record and every storage key, not only the known
 * ones, so a store missed today or added tomorrow fails here.
 */

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Generation, StoreRecord, WriteAnswer } from "./deviceDrafts";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";

const toast = vi.hoisted(() => ({
  error: vi.fn(),
  warning: vi.fn(),
  dismiss: vi.fn(),
}));
vi.mock("sonner", () => ({ toast }));

import { useEditorDraft } from "@/modules/editor/lib/drafts";
import { endPairing } from "./remote/linkStatus";
import {
  installedDeviceDrafts,
  OLDER_EDITOR_PREFIX,
  OLDER_FIELD_PREFIX,
  reopenDeviceDrafts,
  startDeviceDrafts,
  useFieldDraft,
  writeFieldDraft,
} from "./fieldDraft";

/** A web view's storage, every key of it readable by the scan. */
class WebStorage implements Storage {
  readonly items = new Map<string, string>();
  get length(): number {
    return this.items.size;
  }
  key(i: number): string | null {
    return [...this.items.keys()][i] ?? null;
  }
  getItem(name: string): string | null {
    return this.items.get(name) ?? null;
  }
  setItem(name: string, value: string): void {
    this.items.set(name, String(value));
  }
  removeItem(name: string): void {
    this.items.delete(name);
  }
  clear(): void {
    this.items.clear();
  }
}

/** The recovery store, with one write held on its way until released. */
class HeldStore extends MemoryRecoveryStore {
  holdNext = false;
  private release: (() => void) | null = null;

  override async recoveryWrite(record: StoreRecord): Promise<WriteAnswer> {
    if (this.holdNext) {
      this.holdNext = false;
      await new Promise<void>((r) => {
        this.release = r;
      });
    }
    return super.recoveryWrite(record);
  }

  letGo(): void {
    this.release?.();
    this.release = null;
  }
}

/** Every typed text below carries this, so one scan finds any of them. */
const MARK = "TYPED-";
const THEME_KEY = "hylla-ui-theme-shadow";

let local: WebStorage;
let session: WebStorage;
let store: HeldStore;

const at = (seq: number): Generation => ({ epoch: 1, seq });

function seed(key: string, seq: number, body: Record<string, unknown>): void {
  store.records.set(key, { key, generation: at(seq), body });
}

/** Every place on this device a typed text could be left, scanned whole. */
function leftOnDevice(): string[] {
  const found: string[] = [];
  for (const [key, record] of store.records) {
    if (JSON.stringify(record).includes(MARK)) found.push(`record ${key}`);
  }
  for (const [name, s] of [
    ["localStorage", local],
    ["sessionStorage", session],
  ] as const) {
    for (let i = 0; i < s.length; i++) {
      const key = s.key(i) ?? "";
      if (`${key}=${s.getItem(key)}`.includes(MARK)) {
        found.push(`${name} ${key}`);
      }
    }
  }
  const mirror = installedDeviceDrafts()?.under("") ?? [];
  for (const { key, body } of mirror) {
    if (JSON.stringify(body).includes(MARK)) found.push(`page copy ${key}`);
  }
  return found;
}

/** Past every debounce and retry a box arms: the editor's, the board's. */
async function pastEverySave(): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(10_000);
  });
  await installedDeviceDrafts()?.flush();
}

beforeEach(async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
  local = new WebStorage();
  session = new WebStorage();
  vi.stubGlobal("localStorage", local);
  vi.stubGlobal("sessionStorage", session);
  store = new HeldStore();
  // Kept by an earlier launch: a box of every surface that keeps typed text.
  seed("comment/c1", 1, {
    text: `${MARK}comment`,
    to: '{"names":["orch"],"seen":null}',
    links: `[{"key":"l1","target":{"kind":"card","key":"${MARK}link"}}]`,
  });
  seed("answer/c1/q1", 2, {
    text: `${MARK}answer`,
    place: JSON.stringify({
      base: "v1",
      synced: null,
      sent: null,
      pending: JSON.stringify([`${MARK}answer-pending`, [], []]),
    }),
  });
  seed("new-card", 3, {
    title: `${MARK}new-title`,
    details: `${MARK}new-details`,
    to: '{"names":["planner"],"seen":null}',
  });
  seed("markup/m1", 4, { text: `${MARK}markup` });
  seed("editor//notes/plan.md", 5, {
    draft: JSON.stringify({ content: `${MARK}editor-kept`, savedAt: 1 }),
  });
  seed("field/some-later-surface:x", 6, { text: `${MARK}later-surface` });
  // An older build's copies: one moved in at load, one left (its box holds
  // newer words), as a launch leaves them.
  local.setItem(
    `${OLDER_EDITOR_PREFIX}/notes/old.md`,
    JSON.stringify({ content: `${MARK}older-editor`, savedAt: 1 }),
  );
  local.setItem(
    `${OLDER_FIELD_PREFIX}board-comment:c1`,
    `${MARK}older-comment`,
  );
  // Not typed text, and the device's own: it stays.
  local.setItem(THEME_KEY, "dark");
  const drafts = startDeviceDrafts(store);
  await drafts.load();
  await drafts.moved();
  // The launch says the older copy it left; that is not this test's notice.
  toast.error.mockClear();
});

afterEach(() => {
  cleanup();
  reopenDeviceDrafts();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  toast.error.mockClear();
});

describe("a pairing's end leaves no unsent text on the phone", () => {
  it("deletes every box and older copy, and no save on its way or armed writes one back", async () => {
    expect(leftOnDevice().length).toBeGreaterThan(5);

    // Open boxes: a comment being typed, and the file editor with its
    // debounced save armed.
    const field = renderHook(() => useFieldDraft("board-comment:c2"));
    act(() => field.result.current[1](`${MARK}live-comment`));
    const editor = renderHook(() =>
      useEditorDraft({
        enabled: true,
        path: "/notes/live.md",
        ready: true,
        failed: false,
        diskContent: "on disk",
        dirty: true,
        apply: () => {},
      }),
    );
    act(() => editor.result.current.note(`${MARK}editor-pending`));
    // A write on its way to disk as the pairing ends.
    store.holdNext = true;
    act(() => field.result.current[1](`${MARK}live-comment, more`));

    // The sign-out, as `dropPairing` in `MobileApp.tsx` runs it.
    endPairing();

    // The screen is still up until the sign-out's state lands: a key typed
    // into it, or any box's late save, keeps nothing.
    act(() => field.result.current[1](`${MARK}after-sign-out`));
    writeFieldDraft("board-answer:c9:q9", `${MARK}late-save`);
    store.letGo();
    await pastEverySave();
    expect(leftOnDevice()).toEqual([]);

    // The screen closes; nothing it held comes back after.
    field.unmount();
    editor.unmount();
    await pastEverySave();
    expect(leftOnDevice()).toEqual([]);
    expect(store.records.size).toBe(0);
    expect(local.getItem(THEME_KEY)).toBe("dark");
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("keeps what is typed again once a new pairing starts", async () => {
    endPairing();
    await pastEverySave();
    expect(store.records.size).toBe(0);

    reopenDeviceDrafts();
    writeFieldDraft("board-comment:c3", "kept under the new pairing");
    await pastEverySave();
    expect(store.body("comment/c3")).toEqual({
      text: "kept under the new pairing",
    });
  });

  it("forgets a store still opening as it opens, before any box is told", async () => {
    let open: () => void = () => {};
    const opening = new Promise<void>((r) => {
      open = r;
    });
    const slow = new HeldStore();
    for (const [key, record] of store.records) slow.records.set(key, record);
    const load = slow.recoveryLoad.bind(slow);
    slow.recoveryLoad = async () => {
      await opening;
      return load();
    };
    store = slow;
    const drafts = startDeviceDrafts(slow);
    endPairing();
    open();
    await drafts.load();
    await pastEverySave();
    expect(leftOnDevice()).toEqual([]);
  });

  it("says a record it cannot read, which stays, rather than leave it quietly", async () => {
    const odd = new HeldStore();
    const load = odd.recoveryLoad.bind(odd);
    odd.recoveryLoad = async () => ({
      ...(await load()),
      unreadable: [{ file: "a1b2", key: "comment/c7", why: "it is damaged" }],
    });
    const drafts = startDeviceDrafts(odd);
    await drafts.load();
    endPairing();
    await pastEverySave();
    expect(toast.error).toHaveBeenCalledWith(
      "Hylla could not delete your unsent text",
      expect.objectContaining({
        description: expect.stringContaining("it is damaged"),
      }),
    );
  });

  it("says so when a box cannot be deleted, rather than leave it quietly", async () => {
    store.failWith = new Error("the disk is full");
    endPairing();
    await pastEverySave();
    expect(toast.error).toHaveBeenCalledWith(
      "Hylla could not delete your unsent text",
      expect.objectContaining({
        description: expect.stringContaining("the disk is full"),
      }),
    );
  });
});
