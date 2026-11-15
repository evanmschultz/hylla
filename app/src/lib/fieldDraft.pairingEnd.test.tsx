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
import type {
  Generation,
  Purged,
  StoreRecord,
  WriteAnswer,
} from "./deviceDrafts";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";

const toast = vi.hoisted(() => ({
  error: vi.fn(),
  warning: vi.fn(),
  dismiss: vi.fn(),
}));
vi.mock("sonner", () => ({ toast }));

import { useEditorDraft } from "@/modules/editor/lib/drafts";
import { onPairingEndLeft } from "./pairingEndLeft";
import purgeVectors from "./recovery-purge-vectors.json";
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
/** What the sign-out said stays, as the phone's pair screen hears it. */
let told: string[];
let stopTelling: () => void = () => {};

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

/**
 * A store holding one record it cannot read for a named box, one it cannot
 * name, and the older copy the launch moves in, which a sign-out deletes.
 */
async function startWithUnreadable() {
  const odd = new HeldStore();
  odd.unreadable.push(
    { file: "a1b2.json", key: "comment/c7", why: "it is damaged" },
    { file: "c3d4.json", key: null, why: "it is damaged" },
  );
  store = odd;
  const drafts = startDeviceDrafts(odd);
  await drafts.load();
  await drafts.moved();
  await Promise.resolve();
  toast.error.mockClear();
  return { odd, drafts };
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
  told = [];
  // `null` says nothing stays; only what stays is a thing told to him.
  stopTelling = onPairingEndLeft((kind, why) => {
    if (kind === "drafts" && why !== null) told.push(why);
  });
});

afterEach(() => {
  stopTelling();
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
    expect(told).toEqual([]);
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

  it("removes the records it cannot read once every delete has answered", async () => {
    const { odd, drafts } = await startWithUnreadable();
    expect(drafts.state("comment/c7").kind).toBe("unreadable");

    expect(await drafts.forgetAll()).toEqual([]);
    expect(odd.calls.filter((c) => c === "purge")).toHaveLength(1);
    expect(odd.calls[odd.calls.length - 1]).toBe("purge");
    expect(odd.calls.length).toBeGreaterThan(1);
    expect(odd.unreadable).toEqual([]);
    expect(odd.records.size).toBe(0);
  });

  it("says nothing when every unsent text was removed", async () => {
    const { odd } = await startWithUnreadable();
    endPairing();
    await pastEverySave();
    expect(odd.unreadable).toEqual([]);
    expect(told).toEqual([]);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("lets the next pairing type into a box whose unreadable record was removed", async () => {
    const { odd, drafts } = await startWithUnreadable();
    await drafts.forgetAll();
    expect(drafts.state("comment/c7").kind).toBe("empty");
    expect(drafts.unsuccessfulKeys()).toEqual([]);

    reopenDeviceDrafts();
    writeFieldDraft("board-comment:c7", "kept under the new pairing");
    await pastEverySave();
    expect(odd.body("comment/c7")).toEqual({
      text: "kept under the new pairing",
    });
    // A second sign-out has nothing of the first left to report.
    expect(await drafts.forgetAll()).toEqual([]);
  });

  it("deletes a record it could not read at the load but can now", async () => {
    const odd = new HeldStore();
    odd.records.set("comment/c8", {
      key: "comment/c8",
      generation: at(1),
      body: { text: `${MARK}typed-while-locked` },
    });
    const load = odd.recoveryLoad.bind(odd);
    let first = true;
    odd.recoveryLoad = async () => {
      const loaded = await load();
      if (!first) return loaded;
      first = false;
      // Opened while the phone was locked: its bytes could not be read then.
      return {
        ...loaded,
        records: loaded.records.filter((r) => r.key !== "comment/c8"),
        unreadable: [
          { file: "e5f6.json", key: null, why: "read: the phone is locked" },
        ],
      };
    };
    store = odd;
    const drafts = startDeviceDrafts(odd);
    await drafts.load();
    await drafts.moved();

    expect(await drafts.forgetAll()).toEqual([]);
    expect(odd.records.has("comment/c8")).toBe(false);
    expect(leftOnDevice()).toEqual([]);
    // The store's command asks to be the last call of a sign-out.
    expect(odd.calls[odd.calls.length - 1]).toBe("purge");
    expect(odd.calls).toContain("comment/c8");
  });

  it("says each file the store could not remove, with why", async () => {
    const { odd, drafts } = await startWithUnreadable();
    odd.recoveryRemoveUnreadable = async () => ({
      removed: 0,
      left: [
        { file: "a1b2.json", key: "comment/c7", why: "remove: it is locked" },
        { file: "notes.txt", key: null, why: "not a file this store writes" },
      ],
    });
    expect(await drafts.forgetAll()).toEqual([
      { key: "comment/c7", why: "remove: it is locked" },
      { key: "notes.txt", why: "not a file this store writes" },
    ]);
    // Its record is still there, so the box stays paused over it.
    expect(drafts.state("comment/c7").kind).toBe("unreadable");
  });

  it("reads the store's own answer: what the real command left is said, file by file", async () => {
    // `recovery-purge-vectors.json` is the real store's answer, written and
    // held by `crates/hylla-recovery`'s test; a change of its shape on either
    // side fails here or there.
    const purged: Purged = purgeVectors.purged;
    expect(Number.isInteger(purged.removed)).toBe(true);
    expect(purged.left.length).toBeGreaterThan(0);
    for (const u of purged.left) {
      expect(Object.keys(u).sort()).toEqual(["file", "key", "why"]);
      expect(typeof u.file).toBe("string");
      expect(u.key === null || typeof u.key === "string").toBe(true);
      expect(u.why).not.toBe("");
    }
    const { odd, drafts } = await startWithUnreadable();
    odd.recoveryRemoveUnreadable = async () => purged;
    expect(await drafts.forgetAll()).toEqual(
      purged.left.map((u) => ({ key: u.key ?? u.file, why: u.why })),
    );
  });

  it("tells the phone, not a toast, when a file stays", async () => {
    const { odd } = await startWithUnreadable();
    odd.recoveryRemoveUnreadable = async () => ({
      removed: 0,
      left: [
        { file: "a1b2.json", key: "comment/c7", why: "remove: it is locked" },
      ],
    });
    endPairing();
    await pastEverySave();
    expect(told).toEqual([
      "Some of it stays on this device. remove: it is locked",
    ]);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("says once that the unreadable records stay when their removal fails", async () => {
    const { odd, drafts } = await startWithUnreadable();
    odd.recoveryRemoveUnreadable = async () => {
      throw new Error("Command hylla_recovery_remove_unreadable not found");
    };
    const left = await drafts.forgetAll();
    expect(left).toHaveLength(1);
    expect(left[0]?.why).toContain(
      "Command hylla_recovery_remove_unreadable not found",
    );
    expect(drafts.state("comment/c7").kind).toBe("unreadable");
  });

  it("tells the phone when the removal fails", async () => {
    const { odd } = await startWithUnreadable();
    odd.recoveryRemoveUnreadable = async () => {
      throw new Error("the folder cannot be listed");
    };
    endPairing();
    await pastEverySave();
    expect(told).toEqual([
      expect.stringContaining("the folder cannot be listed"),
    ]);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("removes the unreadable records even when the store's load failed", async () => {
    const odd = new HeldStore();
    odd.recoveryLoad = async () => {
      throw new Error("the epoch cannot be saved");
    };
    odd.unreadable.push({ file: "a1b2.json", key: "comment/c7", why: "x" });
    const drafts = startDeviceDrafts(odd, undefined, null);
    await drafts.load();
    const left = await drafts.forgetAll();
    expect(odd.calls).toEqual(["purge"]);
    expect(odd.unreadable).toEqual([]);
    expect(left).toEqual([
      {
        key: "(recovery store)",
        why: "your saved drafts could not be opened: the epoch cannot be saved",
      },
    ]);
  });

  it("says so when a box cannot be deleted, rather than leave it quietly", async () => {
    store.failWith = new Error("the disk is full");
    endPairing();
    await pastEverySave();
    expect(told).toEqual([expect.stringContaining("the disk is full")]);
    expect(toast.error).not.toHaveBeenCalled();
  });
});
