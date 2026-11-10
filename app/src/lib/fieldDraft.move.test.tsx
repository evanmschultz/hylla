// @vitest-environment jsdom

import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StoreRecord, WriteAnswer } from "./deviceDrafts";
import { MemoryRecoveryStore } from "./fieldDraft.test-support";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError } }));

import {
  fieldDraftKey,
  fieldPlace,
  installDeviceDrafts,
  OLDER_FIELD_PREFIX,
  OLDER_PLACE_PREFIX,
  placeOf,
  readFieldDraft,
  readPart,
  startDeviceDrafts,
  useFieldDraft,
  writeFieldDraft,
} from "./fieldDraft";

/** The web view's storage as an older build left it on this device. */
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

const CARD = "hylla.work@main/card/c1";
const TEXT = fieldDraftKey("board-comment", CARD);
const TO = fieldDraftKey("board-comment-to", CARD);
const LINKS = fieldDraftKey("board-links", TEXT);
const PLACE = '{"base":"v1","synced":null,"sent":null}';

/** A half-written comment as an older build kept it: words, recipients, links, place. */
function olderComment(): WebStorage {
  const web = new WebStorage();
  web.setItem(
    OLDER_FIELD_PREFIX + TEXT,
    "half a comment, see [Card](./ref/r1)",
  );
  web.setItem(OLDER_FIELD_PREFIX + TO, '{"names":["orch"],"seen":true}');
  web.setItem(OLDER_FIELD_PREFIX + LINKS, '[{"key":"r1"}]');
  web.setItem(OLDER_PLACE_PREFIX + TEXT, PLACE);
  web.setItem("hylla:unrelated", "kept as it is");
  return web;
}

afterEach(() => {
  cleanup();
  toastError.mockReset();
  installDeviceDrafts(null);
});

describe("drafts an older version kept", () => {
  it("show in their box after the upgrade, and leave the web view's storage once on disk", async () => {
    const web = olderComment();
    const recovery = new MemoryRecoveryStore();
    const drafts = startDeviceDrafts(recovery, () => web);
    const { result } = renderHook(() => useFieldDraft(TEXT));

    await act(() => drafts.load());
    expect(result.current[0]).toBe("half a comment, see [Card](./ref/r1)");
    expect(await drafts.moved()).toEqual([]);

    const box = fieldPlace(TEXT).box;
    const record = recovery.records.get(box);
    expect(record?.body).toEqual({
      text: "half a comment, see [Card](./ref/r1)",
      to: '{"names":["orch"],"seen":true}',
      links: '[{"key":"r1"}]',
      place: PLACE,
    });
    expect(record?.moved_from).toMatch(/^[0-9a-f]{16}$/);
    expect(readPart(placeOf(TEXT))).toBe(PLACE);
    // Removed only now the store holds it; what is not a draft stays.
    expect([...web.items.keys()]).toEqual(["hylla:unrelated"]);
    expect(toastError).not.toHaveBeenCalled();
  });

  it("stay in the web view's storage, said loudly, when the store cannot take them", async () => {
    const web = olderComment();
    const before = new Map(web.items);
    const recovery = new MemoryRecoveryStore();
    recovery.failWith = new Error("disk full");
    const drafts = startDeviceDrafts(recovery, () => web);
    const { result } = renderHook(() => useFieldDraft(TEXT));

    await act(() => drafts.load());
    const problems = await drafts.moved();

    // Still shown here, and still in the older storage: nothing is lost.
    expect(result.current[0]).toBe("half a comment, see [Card](./ref/r1)");
    expect(web.items).toEqual(before);
    expect(problems).toEqual([
      { key: fieldPlace(TEXT).box, why: expect.stringContaining("disk full") },
    ]);
    await vi.waitFor(() =>
      expect(toastError).toHaveBeenCalledWith(
        "Some drafts from an older version were not moved",
        expect.objectContaining({
          description: expect.stringContaining("still on this device"),
        }),
      ),
    );
  });

  it("are moved once: words typed after the move outlive a later launch that finds the older copy", async () => {
    const box = fieldPlace(TEXT).box;
    const web = olderComment();
    const recovery = new MemoryRecoveryStore();
    const first = startDeviceDrafts(recovery, () => web);
    await first.load();
    expect(await first.moved()).toEqual([]);
    // Typed into after the move, in the same launch, and kept.
    writeFieldDraft(TEXT, "newer words, typed after the upgrade");
    expect(await first.flush()).toEqual([]);
    // That launch ended between the store's answer and the older copy's
    // removal, so the next launch finds the older copy again.
    const again = olderComment();

    const second = startDeviceDrafts(recovery, () => again);
    await second.load();
    expect(await second.moved()).toEqual([]);
    expect(readFieldDraft(TEXT)).toBe("newer words, typed after the upgrade");
    expect(recovery.body(box)?.text).toBe(
      "newer words, typed after the upgrade",
    );
    expect([...again.items.keys()]).toEqual(["hylla:unrelated"]);

    // The newer launch writes; a write the first launch still had on its way
    // lands after, and is refused, so it never puts its words over these.
    writeFieldDraft(TEXT, "typed in the newer launch");
    expect(await second.flush()).toEqual([]);
    first.update(box, (was) => ({
      ...was,
      text: "late, from the first launch",
    }));
    expect(await first.flush()).toEqual([box]);
    expect(first.state(box).kind).toBe("not-kept");
    expect(recovery.body(box)?.text).toBe("typed in the newer launch");
  });
});

/**
 * The recovery store, whose writes wait until the test answers them, each as
 * the test chooses: kept as the store keeps it, or refused.
 */
class AnsweredByHand extends MemoryRecoveryStore {
  private readonly held: ((answer: WriteAnswer | null) => void)[] = [];

  override recoveryWrite(record: StoreRecord): Promise<WriteAnswer> {
    return new Promise((resolve) => {
      this.held.push((answer) => {
        if (answer !== null) resolve(answer);
        else resolve(super.recoveryWrite(record));
      });
    });
  }

  get waiting(): number {
    return this.held.length;
  }

  /** Answers the oldest held write: `null` keeps it as the store does. */
  answer(answer: WriteAnswer | null = null): void {
    this.held.shift()?.(answer);
  }
}

describe("an older draft's copy in the web view's storage", () => {
  it("stays there while its move into the store has not been answered", async () => {
    const web = olderComment();
    const before = new Map(web.items);
    const recovery = new AnsweredByHand();
    const drafts = startDeviceDrafts(recovery, () => web);
    await drafts.load();

    expect(recovery.waiting).toBe(1);
    // A quit now loses nothing: the words are still where the older build
    // kept them.
    expect(web.items).toEqual(before);
    let settled = false;
    void drafts.moved().then(() => {
      settled = true;
    });
    await Promise.resolve();
    expect(settled).toBe(false);

    recovery.answer();
    expect(await drafts.moved()).toEqual([]);
    expect([...web.items.keys()]).toEqual(["hylla:unrelated"]);
  });

  it.each([
    [
      { kind: "stale", kept: { epoch: 9, seq: 1 } } as WriteAnswer,
      "a newer copy of this box is kept from another window",
    ],
    [
      { kind: "unreadable", why: "damaged: expected value" } as WriteAnswer,
      "damaged: expected value",
    ],
  ])("stays there, said, when the store answers %o", async (answer, why) => {
    const web = olderComment();
    const before = new Map(web.items);
    const recovery = new AnsweredByHand();
    const drafts = startDeviceDrafts(recovery, () => web);
    await drafts.load();

    recovery.answer(answer);
    const problems = await drafts.moved();

    expect(web.items).toEqual(before);
    expect(problems).toEqual([
      { key: fieldPlace(TEXT).box, why: expect.stringContaining(why) },
    ]);
    expect(recovery.records.size).toBe(0);
    await vi.waitFor(() =>
      expect(toastError).toHaveBeenCalledWith(
        "Some drafts from an older version were not moved",
        expect.anything(),
      ),
    );
  });

  it("never overwrite newer words the store already keeps for that box", async () => {
    const web = olderComment();
    const recovery = new MemoryRecoveryStore();
    await recovery.recoveryWrite({
      key: fieldPlace(TEXT).box,
      generation: { epoch: 1, seq: 1 },
      body: { text: "typed after the upgrade" },
    });
    const drafts = startDeviceDrafts(recovery, () => web);
    await drafts.load();
    const problems = await drafts.moved();

    expect(recovery.body(fieldPlace(TEXT).box)).toEqual({
      text: "typed after the upgrade",
    });
    expect(problems.map((p) => p.key)).toEqual([fieldPlace(TEXT).box]);
    expect(web.getItem(OLDER_FIELD_PREFIX + TEXT)).toBe(
      "half a comment, see [Card](./ref/r1)",
    );
  });
});
