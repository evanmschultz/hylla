// @vitest-environment jsdom

/**
 * What the phone keeps of a computer's board after that pairing ends: nothing.
 * A save of the board copy still on its way, or one made as the board closes,
 * must not write the old computer's board back after the forget.
 */

import { BoardReader, type BoardReadState } from "@/lib/boardReader";
import type { BoardCopy } from "@/lib/boardSync";
import { TEST_BOARD_SYNC, wholeChanges } from "@/lib/boardSync.test-support";
import type { HyllaClient, KanbanBoard } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import offline from "../../../mobile/src-tauri/defaults/phone-offline.json";
import {
  boardCacheFile,
  forgetBoards,
  forgetEverySavedBoard,
  KEY_SAVED_BOARDS,
  phoneBoardCopyStore,
} from "./boardCache";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

afterEach(() => {
  phoneBoardCopyStore(null);
  clearMocks();
});

const DESKTOP = { fingerprint: "AB12:cd34" };
const OLD_WORDS = "Words only the old computer's board holds.";
const copyAt = (at: number) =>
  ({ at, words: OLD_WORDS }) as unknown as BoardCopy;

/** The sign-out as `dropPairing` in `MobileApp.tsx` runs it, after `link_forget`. */
async function signOut(): Promise<void> {
  endPairing();
  phoneBoardCopyStore(null);
  expect(await forgetEverySavedBoard([DESKTOP.fingerprint], null)).toEqual({
    stays: null,
    mayStay: null,
  });
}

const MAY_STAY_EARLIER =
  "It may stay on this device. Hylla cannot tell whether an earlier version saved a board here.";

function isCopyWrite(cmd: string, args: unknown): boolean {
  return (
    cmd === "plugin:store|set" &&
    (args as { key?: unknown } | undefined)?.key === "board.with_adds"
  );
}

describe("a pairing's end leaves no board of it on the phone", () => {
  it("a save under way when the forget runs leaves the store empty once it lands", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    let release: () => void = () => {};
    const held = new Promise<void>((r) => {
      release = r;
    });
    let reached: () => void = () => {};
    const atWrite = new Promise<void>((r) => {
      reached = r;
    });
    mockPhoneShell({
      files,
      hold: (cmd, args) => {
        if (!isCopyWrite(cmd, args)) return undefined;
        reached();
        return held;
      },
    });
    const store = phoneBoardCopyStore(DESKTOP);
    const saving = store?.save(copyAt(1), "2026-11-13T00:00:00.000Z");
    await atWrite;

    const forgetting = signOut();
    // The forget has every chance to clear the file before the save lands.
    await new Promise((r) => setTimeout(r, 50));
    release();
    await Promise.all([saving, forgetting]);

    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
  });

  it("a save asked for after the end, as the board closes, writes nothing", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    mockPhoneShell({ files });
    const store = phoneBoardCopyStore(DESKTOP);
    await store?.save(copyAt(1), "2026-11-13T00:00:00.000Z");
    expect(JSON.stringify(files[boardCacheFile(DESKTOP)])).toContain(OLD_WORDS);

    await signOut();
    await store?.save(copyAt(2), "2026-11-13T00:00:01.000Z");

    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    expect(await store?.load()).toBeNull();
  });

  it("the board reader's last save, made when its screen closes after the sign-out, writes nothing", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    const board: KanbanBoard = {
      columns: [{ name: "backlog", position: 0 }],
      runs: [],
      cards: [],
      free_cards: [
        {
          id: "hylla.work@main/card/old",
          title: OLD_WORDS,
          column: "backlog",
          branch: null,
          body: OLD_WORDS,
          version: "old-v",
          author: "orchestrator",
          created_seq: 1,
          topped_seq: 1,
          updated_seq: 1,
          comments: [],
          questions: [],
          outcomes: [],
        },
      ],
    };
    mockPhoneShell({ files });
    let mark = 0;
    const desktop = {
      // A mark that moves on every read: the board is never quiet, so the
      // newest copy waits for the screen to close to be kept.
      kanbanBoardMark: async () => ({ mark: String(++mark) }),
      kanbanBoardSince: async () => wholeChanges(board),
      boardSyncSettings: async () => TEST_BOARD_SYNC,
      kanbanCard: async () => ({ card: null, free_card: null }),
    } as unknown as HyllaClient;
    const reader = new BoardReader(desktop, phoneBoardCopyStore(DESKTOP));
    let last: BoardReadState = reader.current;
    const stop = reader.watch((s) => {
      last = s;
    }, 60_000);
    await expect.poll(() => (last.reads >= 1 ? true : last.error)).toBe(true);
    await expect
      .poll(() => JSON.stringify(files[boardCacheFile(DESKTOP)] ?? {}))
      .toContain(OLD_WORDS);
    await reader.refresh();
    expect(last.reads).toBeGreaterThanOrEqual(2);

    await signOut();
    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
    stop();
    await new Promise((r) => setTimeout(r, 50));

    expect(files[boardCacheFile(DESKTOP)]).toEqual({});
  });

  it("a save lists the computer before its copy, and the sign-out leaves no entry in the list", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    const calls = mockPhoneShell({ files });
    await phoneBoardCopyStore(DESKTOP)?.save(
      copyAt(1),
      "2026-11-13T00:00:00.000Z",
    );
    const listed = structuredClone(files[PHONE_STORE]?.[KEY_SAVED_BOARDS]);
    const firstWrites = calls
      .filter((c) => c.cmd === "plugin:store|set")
      .map((c) => (c.args as { key?: unknown }).key);

    await signOut();

    expect([
      listed,
      firstWrites,
      files[PHONE_STORE]?.[KEY_SAVED_BOARDS],
      files[boardCacheFile(DESKTOP)],
    ]).toEqual([
      [DESKTOP.fingerprint],
      [KEY_SAVED_BOARDS, "board.with_adds"],
      [],
      {},
    ]);
  });

  it("a list that cannot be written keeps no copy, and the save says why", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    mockPhoneShell({
      files,
      answer: (cmd, args) => {
        if (
          cmd === "plugin:store|set" &&
          (args as { key?: unknown }).key === KEY_SAVED_BOARDS
        ) {
          throw new Error("the disk is locked");
        }
        return undefined;
      },
    });

    await expect(
      phoneBoardCopyStore(DESKTOP)?.save(copyAt(1), "2026-11-13T00:00:00.000Z"),
    ).rejects.toThrow("the disk is locked");
    expect(files[boardCacheFile(DESKTOP)]).toBeUndefined();
  });

  it("a list that could not be saved is saved by the next save, before its copy", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    // The phone store is the one the list is set in; only its first save fails.
    let phoneRid: unknown;
    let failed = false;
    let listedAtCopy: unknown = "no copy write";
    const calls = mockPhoneShell({
      files,
      answer: (cmd, args) => {
        const a = args as { rid?: unknown; key?: unknown };
        if (cmd === "plugin:store|set" && a.key === KEY_SAVED_BOARDS) {
          phoneRid = a.rid;
        }
        if (cmd === "plugin:store|save" && a.rid === phoneRid && !failed) {
          failed = true;
          throw new Error("the disk is full");
        }
        if (isCopyWrite(cmd, args)) {
          listedAtCopy = structuredClone(
            files[PHONE_STORE]?.[KEY_SAVED_BOARDS],
          );
        }
        return undefined;
      },
    });
    const store = phoneBoardCopyStore(DESKTOP);

    await expect(
      store?.save(copyAt(1), "2026-11-13T00:00:00.000Z"),
    ).rejects.toThrow("the disk is full");
    expect(files[boardCacheFile(DESKTOP)]).toBeUndefined();
    const retryFrom = calls.length;
    await store?.save(copyAt(2), "2026-11-13T00:00:01.000Z");

    const retry = calls.slice(retryFrom);
    const phoneSave = retry.findIndex(
      (c) =>
        c.cmd === "plugin:store|save" &&
        (c.args as { rid?: unknown }).rid === phoneRid,
    );
    const copySet = retry.findIndex((c) => isCopyWrite(c.cmd, c.args));
    expect([
      listedAtCopy,
      phoneSave >= 0 && phoneSave < copySet,
      files[PHONE_STORE]?.[KEY_SAVED_BOARDS],
      (
        files[boardCacheFile(DESKTOP)]?.["board.with_adds"] as {
          copy?: unknown;
        }
      )?.copy,
    ]).toEqual([[DESKTOP.fingerprint], true, [DESKTOP.fingerprint], copyAt(2)]);

    await signOut();
  });

  it("a list the store cannot read fails the load and changes nothing, and a damaged sign-out still finds every listed board", async () => {
    const A = { fingerprint: "AA11:bb22" };
    const B = { fingerprint: "CC33:dd44" };
    const saved = { "board.with_adds": { copy: copyAt(1), savedAt: "x" } };
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: {
        ...offline,
        [KEY_SAVED_BOARDS]: [A.fingerprint, B.fingerprint],
      },
      [boardCacheFile(A)]: structuredClone(saved),
      [boardCacheFile(B)]: structuredClone(saved),
    };
    let failed = false;
    mockPhoneShell({
      files,
      answer: (cmd, args) => {
        const key = (args as { key?: unknown }).key;
        if (cmd === "plugin:store|get" && key === KEY_SAVED_BOARDS && !failed) {
          failed = true;
          throw new Error("the settings file is locked");
        }
        return undefined;
      },
    });

    await expect(phoneBoardCopyStore(A)?.load()).rejects.toThrow(
      "the settings file is locked",
    );
    const listedAfterLoad = structuredClone(
      files[PHONE_STORE]?.[KEY_SAVED_BOARDS],
    );
    endPairing();
    phoneBoardCopyStore(null);
    const left = await forgetBoards(null);

    expect([
      listedAfterLoad,
      left,
      files[boardCacheFile(A)],
      files[boardCacheFile(B)],
    ]).toEqual([
      [A.fingerprint, B.fingerprint],
      { stays: null, mayStay: MAY_STAY_EARLIER },
      {},
      {},
    ]);
  });

  it("a list the store cannot read at a sign-out is said and left as it is", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline, [KEY_SAVED_BOARDS]: [DESKTOP.fingerprint] },
    };
    mockPhoneShell({
      files,
      answer: (cmd, args) => {
        const key = (args as { key?: unknown }).key;
        if (cmd === "plugin:store|get" && key === KEY_SAVED_BOARDS) {
          throw new Error("the settings file is locked");
        }
        return undefined;
      },
    });
    endPairing();

    const left = await forgetEverySavedBoard([], null, true);

    expect([left, files[PHONE_STORE]?.[KEY_SAVED_BOARDS]]).toEqual([
      {
        stays: null,
        mayStay: `${MAY_STAY_EARLIER} Hylla could not read which computers it saved boards for: the settings file is locked`,
      },
      [DESKTOP.fingerprint],
    ]);
  });

  // Never written anew: what it named is not known, and an empty list in its
  // place would let a later sign-out say nothing of a board it left.
  it("a damaged list keeps no copy, and each sign-out says so and leaves the list as it is", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline, [KEY_SAVED_BOARDS]: "not a list" },
    };
    mockPhoneShell({ files });

    await expect(
      phoneBoardCopyStore(DESKTOP)?.save(copyAt(1), "2026-11-13T00:00:00.000Z"),
    ).rejects.toThrow("its list of saved boards is damaged");
    const fileAfterSave = files[boardCacheFile(DESKTOP)];
    const listAfterSave = files[PHONE_STORE]?.[KEY_SAVED_BOARDS];
    endPairing();
    phoneBoardCopyStore(null);
    const left = await forgetEverySavedBoard([DESKTOP.fingerprint], null);
    const listAfterSignOut = structuredClone(
      files[PHONE_STORE]?.[KEY_SAVED_BOARDS],
    );
    await expect(
      phoneBoardCopyStore(DESKTOP)?.save(copyAt(2), "2026-11-13T00:00:01.000Z"),
    ).rejects.toThrow("its list of saved boards is damaged");
    endPairing();
    phoneBoardCopyStore(null);
    const leftAgain = await forgetEverySavedBoard([DESKTOP.fingerprint], null);

    const said = {
      stays: null,
      mayStay:
        "It may stay on this device. Hylla could not read which computers it saved boards for: its list of saved boards is damaged",
    };
    expect([
      fileAfterSave,
      listAfterSave,
      left,
      listAfterSignOut,
      leftAgain,
      files[PHONE_STORE]?.[KEY_SAVED_BOARDS],
      files[boardCacheFile(DESKTOP)]?.["board.with_adds"],
    ]).toEqual([
      undefined,
      "not a list",
      said,
      "not a list",
      said,
      "not a list",
      undefined,
    ]);
  });

  it("a new pairing with the same computer opens its file afresh and keeps its board as on a first start", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    const calls = mockPhoneShell({ files });
    await phoneBoardCopyStore(DESKTOP)?.save(
      copyAt(1),
      "2026-11-13T00:00:00.000Z",
    );
    await signOut();
    const loadsBefore = calls.filter(
      (c) =>
        c.cmd === "plugin:store|load" &&
        (c.args as { path?: unknown }).path === boardCacheFile(DESKTOP),
    ).length;

    const again = phoneBoardCopyStore(DESKTOP);
    expect(await again?.load()).toBeNull();
    await again?.save(copyAt(7), "2026-11-13T00:00:02.000Z");

    expect((await again?.load())?.copy.at).toBe(7);
    // The old pairing's handle was let go: the new pairing opens the file again.
    expect(
      calls.filter(
        (c) =>
          c.cmd === "plugin:store|load" &&
          (c.args as { path?: unknown }).path === boardCacheFile(DESKTOP),
      ).length,
    ).toBe(loadsBefore + 1);
  });
});
