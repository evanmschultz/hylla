// @vitest-environment jsdom

import { settleToasts } from "@/components/ui/sonner.test-support";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from "@testing-library/react";
import { Toaster } from "sonner";
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";
import type { RecoveryLoaded } from "./deviceDrafts";
import {
  fieldPlace,
  installDeviceDrafts,
  NOT_OPENED_TITLE,
  startDeviceDrafts,
  useFieldDraft,
} from "./fieldDraft";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";

/**
 * A store that has not opened yet, as a phone's is when the page asks before
 * the app's setup hook ran (`mobile/src-tauri/src/recovery.rs`).
 */
class OpensLater extends MemoryRecoveryStore {
  open = false;
  loads = 0;
  override async recoveryLoad(): Promise<RecoveryLoaded> {
    this.loads += 1;
    if (!this.open) throw new Error("the recovery store has not opened yet");
    return super.recoveryLoad();
  }
}

async function keptOnThisPhone(): Promise<OpensLater> {
  const store = new OpensLater();
  await store.recoveryWrite({
    key: fieldPlace("k").box,
    generation: { epoch: 1, seq: 1 },
    body: { text: "kept on this phone" },
  });
  return store;
}

// Each page here tries its open once, as "Try again" does; the page's own
// second try is `fieldDraft.secondTry.test.tsx`'s.
afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
  vi.restoreAllMocks();
});
afterAll(settleToasts);

describe("saved drafts that could not be opened", () => {
  it("offer Try again, and once the store answers the kept words show", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = await keptOnThisPhone();
    render(<Toaster />);
    const drafts = startDeviceDrafts(store, () => null, null);
    const { result } = renderHook(() => useFieldDraft("k"));

    const again = await screen.findByRole("button", { name: "Try again" });
    expect(screen.getByText(NOT_OPENED_TITLE)).toBeTruthy();
    expect(screen.getByText(/has not opened yet/)).toBeTruthy();
    expect(result.current[0]).toBe("");
    // A native button: Tab reaches it and Enter or Space presses it.
    expect(again.tagName).toBe("BUTTON");
    expect(logged).toHaveBeenCalledWith(
      expect.stringContaining("has not opened yet"),
    );

    store.open = true;
    await act(async () => {
      fireEvent.click(again);
      await drafts.load();
    });

    expect(store.loads).toBe(2);
    expect(drafts.loadStatus()).toBe("loaded");
    expect(result.current[0]).toBe("kept on this phone");
    // Opened: nothing is left saying it could not be.
    await waitFor(() =>
      expect(screen.queryByText(NOT_OPENED_TITLE)).toBeNull(),
    );
    // Typing is kept again, on top of what was kept.
    act(() => result.current[1]("kept on this phone, and more"));
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace("k").box)).toEqual({
      text: "kept on this phone, and more",
    });
  });

  it("say so again, still with Try again, when the second try fails too", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const store = await keptOnThisPhone();
    render(<Toaster />);
    const drafts = startDeviceDrafts(store, () => null, null);
    const { result } = renderHook(() => useFieldDraft("k"));

    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    await act(() => drafts.load());

    expect(store.loads).toBe(2);
    expect(drafts.loadStatus()).toBe("failed");
    // Still up, after sonner's removal delay: the try kept it open.
    await new Promise((r) => setTimeout(r, 300));
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(screen.getByText(NOT_OPENED_TITLE)).toBeTruthy();
    expect(result.current[0]).toBe("");
  });

  it("keep words typed while closed once Try again opens them, over the older kept words", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const store = await keptOnThisPhone();
    render(<Toaster />);
    const drafts = startDeviceDrafts(store, () => null, null);
    const { result } = renderHook(() => useFieldDraft("k"));
    const again = await screen.findByRole("button", { name: "Try again" });

    act(() => result.current[1]("typed while closed"));
    expect(result.current[0]).toBe("typed while closed");

    store.open = true;
    await act(async () => {
      fireEvent.click(again);
      await drafts.load();
    });

    expect(drafts.loadStatus()).toBe("loaded");
    expect(result.current[0]).toBe("typed while closed");
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace("k").box)).toEqual({
      text: "typed while closed",
    });
  });

  it("keep words typed while the first load is still opening", async () => {
    const store = await keptOnThisPhone();
    store.open = true;
    let answer = (): void => {};
    const answered = new Promise<void>((r) => {
      answer = r;
    });
    const load = store.recoveryLoad.bind(store);
    store.recoveryLoad = async () => {
      await answered;
      return load();
    };
    const drafts = startDeviceDrafts(store, () => null, null);
    const { result } = renderHook(() => useFieldDraft("k"));
    expect(drafts.loadStatus()).toBe("loading");

    act(() => result.current[1]("typed while opening"));
    expect(result.current[0]).toBe("typed while opening");

    await act(async () => {
      answer();
      await drafts.load();
    });

    expect(drafts.loadStatus()).toBe("loaded");
    expect(result.current[0]).toBe("typed while opening");
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace("k").box)).toEqual({
      text: "typed while opening",
    });
  });

  it("show the kept words when what was typed while closed was wiped again", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const store = await keptOnThisPhone();
    const drafts = startDeviceDrafts(store, () => null, null);
    const { result } = renderHook(() => useFieldDraft("k"));
    await act(() => drafts.load());

    act(() => result.current[1]("x"));
    act(() => result.current[1](""));
    store.open = true;
    await act(() => drafts.retry());

    expect(result.current[0]).toBe("kept on this phone");
    expect(await drafts.flush()).toEqual([]);
    expect(store.body(fieldPlace("k").box)).toEqual({
      text: "kept on this phone",
    });
  });
});
