// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RecoveryLoaded } from "./deviceDrafts";
import {
  fieldPlace,
  forgetDeviceDrafts,
  installDeviceDrafts,
  LOAD_AGAIN_MS,
  NOT_OPENED_TITLE,
  startDeviceDrafts,
  useFieldDraft,
} from "./fieldDraft";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";
import { ASIDE_PREFIX } from "./setAside";

/**
 * The store's first open fails, as a phone's does when the page asks before
 * the app's setup hook ran (`mobile/src-tauri/src/recovery.rs`): the page
 * tries once more by itself, a moment later, before it says anything.
 */
class Opens extends MemoryRecoveryStore {
  /** Which loads, counted from 1, fail. */
  failing = new Set<number>([1]);
  loads = 0;
  override async recoveryLoad(): Promise<RecoveryLoaded> {
    this.loads += 1;
    if (this.failing.has(this.loads)) {
      throw new Error("the recovery store has not opened yet");
    }
    return super.recoveryLoad();
  }
}

const BOX = fieldPlace("k").box;

async function keptBefore(): Promise<Opens> {
  const store = new Opens();
  await store.recoveryWrite({
    key: BOX,
    generation: { epoch: 1, seq: 1 },
    body: { text: "kept before" },
  });
  return store;
}

/** Each time the page said its drafts could not be opened, with its options. */
function notOpenedSaid(): { action: { onClick: (e: unknown) => void } }[] {
  return vi
    .mocked(toast.error)
    .mock.calls.filter(([title]) => title === NOT_OPENED_TITLE)
    .map(([, opts]) => opts as { action: { onClick: (e: unknown) => void } });
}

/** Lets every answer already on its way land, with no timer moved. */
async function settle(): Promise<void> {
  await act(async () => {
    for (let i = 0; i < 20; i++) await Promise.resolve();
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(toast, "error").mockImplementation(() => "");
  vi.spyOn(toast, "dismiss").mockImplementation(() => "");
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("a store whose first open fails", () => {
  it("is tried once more by itself, still opening meanwhile, and says nothing when that opens it", async () => {
    const store = await keptBefore();
    const drafts = startDeviceDrafts(store, () => null);
    const { result } = renderHook(() => useFieldDraft("k"));
    await settle();

    expect(store.loads).toBe(1);
    // Waiting for the second try is still opening, as the first was.
    expect(drafts.loadStatus()).toBe("loading");
    expect(drafts.loadFailure()).toBeNull();
    expect(drafts.state(BOX).kind).toBe("loading");
    expect(notOpenedSaid()).toHaveLength(0);

    act(() => result.current[1]("typed meanwhile"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(LOAD_AGAIN_MS - 1);
    });
    expect(store.loads).toBe(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    await settle();

    expect(store.loads).toBe(2);
    expect(drafts.loadStatus()).toBe("loaded");
    expect(notOpenedSaid()).toHaveLength(0);
    // What was typed stays, and goes over the older words, set aside first.
    expect(result.current[0]).toBe("typed meanwhile");
    await act(async () => {
      await drafts.flush();
    });
    expect(store.body(BOX)).toEqual({ text: "typed meanwhile" });
    const asides = [...store.records.values()].filter((r) =>
      r.key.startsWith(ASIDE_PREFIX),
    );
    expect(asides.map((r) => r.body.text)).toEqual(["kept before"]);
  });

  it("shows the kept words once the second try opens it, when nothing was typed", async () => {
    const store = await keptBefore();
    const drafts = startDeviceDrafts(store, () => null);
    const { result } = renderHook(() => useFieldDraft("k"));
    await settle();
    expect(result.current[0]).toBe("");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(LOAD_AGAIN_MS);
    });
    await settle();
    expect(drafts.loadStatus()).toBe("loaded");
    expect(result.current[0]).toBe("kept before");
    expect(notOpenedSaid()).toHaveLength(0);
  });

  it("says it could not be opened once, only after the second try fails too", async () => {
    const store = await keptBefore();
    store.failing = new Set([1, 2]);
    const drafts = startDeviceDrafts(store, () => null);
    await settle();
    expect(notOpenedSaid()).toHaveLength(0);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(LOAD_AGAIN_MS);
    });
    await settle();

    expect(store.loads).toBe(2);
    expect(drafts.loadStatus()).toBe("failed");
    expect(notOpenedSaid()).toHaveLength(1);
    // Nothing more waits to try by itself.
    expect(vi.getTimerCount()).toBe(0);
  });

  it("still opens by Try again after both tries failed, and never tries a third time by itself", async () => {
    const store = await keptBefore();
    store.failing = new Set([1, 2, 3]);
    const drafts = startDeviceDrafts(store, () => null);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(LOAD_AGAIN_MS);
    });
    await settle();
    const [said] = notOpenedSaid();

    // Try again, which fails: said again, and no try of its own follows.
    await act(async () => {
      said?.action.onClick({ preventDefault: () => {} });
      await drafts.load();
    });
    await settle();
    expect(store.loads).toBe(3);
    expect(notOpenedSaid()).toHaveLength(2);
    expect(vi.getTimerCount()).toBe(0);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(LOAD_AGAIN_MS * 10);
    });
    expect(store.loads).toBe(3);

    // Try again, which opens it.
    const { result } = renderHook(() => useFieldDraft("k"));
    await act(async () => {
      notOpenedSaid()[1]?.action.onClick({ preventDefault: () => {} });
      await drafts.load();
    });
    await settle();
    expect(store.loads).toBe(4);
    expect(drafts.loadStatus()).toBe("loaded");
    expect(result.current[0]).toBe("kept before");
    expect(toast.dismiss).toHaveBeenCalled();
  });

  it("leaves no try behind when the page lets go of the store while it waits", async () => {
    const store = await keptBefore();
    startDeviceDrafts(store, () => null);
    await settle();
    expect(vi.getTimerCount()).toBe(1);

    installDeviceDrafts(null);
    expect(vi.getTimerCount()).toBe(0);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(LOAD_AGAIN_MS * 10);
    });
    await settle();
    expect(store.loads).toBe(1);
    expect(notOpenedSaid()).toHaveLength(0);
  });

  it("tries at once, with no try left waiting, when the pairing ends while it waits", async () => {
    const store = await keptBefore();
    const drafts = startDeviceDrafts(store, () => null);
    await settle();
    expect(vi.getTimerCount()).toBe(1);

    let forgot = false;
    void forgetDeviceDrafts().then(() => {
      forgot = true;
    });
    expect(vi.getTimerCount()).toBe(0);
    await settle();
    await act(async () => {
      await drafts.flush();
    });
    await settle();

    // The try ran then, so the sign-out reached every kept word.
    expect(store.loads).toBeGreaterThanOrEqual(2);
    expect(forgot).toBe(true);
    expect(store.records.size).toBe(0);
    expect(notOpenedSaid()).toHaveLength(0);
  });
});
