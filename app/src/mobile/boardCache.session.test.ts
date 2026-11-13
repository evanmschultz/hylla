// @vitest-environment jsdom

/**
 * Where the phone keeps a paired desktop's board, as its owner declares, in
 * the phone shell's store files (`phoneShell.test-support`, whose real tier is
 * `mobile/src-tauri`). What a whole board session against the real desktop
 * leaves on the phone is `boardCache.desktop-link.test.ts`.
 */

import type { BoardCopy } from "@/lib/boardSync";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import offline from "../../../mobile/src-tauri/defaults/phone-offline.json";
import {
  boardCacheFile,
  forgetSavedBoard,
  KEY_BOARD_LIST,
  KEY_OPENED_THREADS,
  phoneBoardCopyStore,
  setKeepBoardList,
} from "./boardCache";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

afterEach(() => {
  phoneBoardCopyStore(null);
  clearMocks();
});

const DESKTOP = { fingerprint: "AB12:cd34" };
const OTHER = { fingerprint: "ef56-7890" };
const copyAt = (at: number) => ({ at }) as unknown as BoardCopy;

describe("where the phone keeps a desktop's board", () => {
  it("names one file per desktop by its key's fingerprint", () => {
    expect(boardCacheFile(DESKTOP)).toBe("board-cache.ab12-cd34.json");
    expect(() => boardCacheFile({ fingerprint: "::" })).toThrow(
      "names no file",
    );
  });

  it("keeps each paired desktop's board apart, and forgetting one empties only its own", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    mockPhoneShell({ files });
    const one = phoneBoardCopyStore(DESKTOP);
    const two = phoneBoardCopyStore(OTHER);
    await one?.save(copyAt(1), "2026-10-12T00:00:00.000Z");
    await two?.save(copyAt(2), "2026-10-12T00:00:01.000Z");
    expect((await one?.load())?.copy.at).toBe(1);
    expect((await two?.load())?.copy.at).toBe(2);

    await forgetSavedBoard(DESKTOP);
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    expect((await two?.load())?.copy.at).toBe(2);
    expect(phoneBoardCopyStore(null)).toBeNull();
  });

  it("keeps nothing while the owner declares the board list not kept, and empties what was kept", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline, [KEY_BOARD_LIST]: false },
      [boardCacheFile(DESKTOP)]: { board: { copy: { at: 9 }, savedAt: "x" } },
    };
    mockPhoneShell({ files });
    const store = phoneBoardCopyStore(DESKTOP);
    expect(await store?.load()).toBeNull();
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    await store?.save(copyAt(3), "2026-10-12T00:00:00.000Z");
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
  });

  it("turned off by the owner, deletes the paired desktop's saved board at once and keeps no more", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    mockPhoneShell({ files });
    const store = phoneBoardCopyStore(DESKTOP);
    await store?.save(copyAt(4), "2026-10-12T00:00:00.000Z");
    expect(files[boardCacheFile(DESKTOP)]).not.toEqual({});

    await setKeepBoardList(false);
    expect(files[PHONE_STORE]?.[KEY_BOARD_LIST]).toBe(false);
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    await store?.save(copyAt(5), "2026-10-12T00:00:01.000Z");
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});

    await setKeepBoardList(true);
    await store?.save(copyAt(6), "2026-10-12T00:00:02.000Z");
    expect((await store?.load())?.copy.at).toBe(6);
  });

  it("drops a copy saved before cards carried their parent, so the next answer is the whole board", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
      [boardCacheFile(DESKTOP)]: { board: { copy: { at: 9 }, savedAt: "x" } },
    };
    mockPhoneShell({ files });
    const store = phoneBoardCopyStore(DESKTOP);
    expect(await store?.load()).toBeNull();
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    await store?.save(copyAt(10), "2026-10-12T00:00:00.000Z");
    expect((await store?.load())?.copy.at).toBe(10);
  });

  it("drops a copy saved before cards listed the adds of a recipient, so the next answer is the whole board", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
      [boardCacheFile(DESKTOP)]: {
        "board.with_parents": { copy: { at: 9 }, savedAt: "x" },
      },
    };
    mockPhoneShell({ files });
    const store = phoneBoardCopyStore(DESKTOP);
    expect(await store?.load()).toBeNull();
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    await store?.save(copyAt(10), "2026-10-12T00:00:00.000Z");
    expect((await store?.load())?.copy.at).toBe(10);
  });

  it("fails a load and a save with why, when the declaration cannot be honoured", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline, [KEY_OPENED_THREADS]: "last_viewed" },
    };
    mockPhoneShell({ files });
    const store = phoneBoardCopyStore(DESKTOP);
    await expect(store?.load()).rejects.toThrow(
      /keeps no board while away: offline\.opened_threads/,
    );
    await expect(
      store?.save(copyAt(1), "2026-10-12T00:00:00.000Z"),
    ).rejects.toThrow(/question 8/);
    expect(files[boardCacheFile(DESKTOP)]).toBeUndefined();
  });
});
