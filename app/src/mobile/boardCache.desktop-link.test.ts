// @vitest-environment node

/**
 * A board session against the REAL desktop `/rpc` (requirements A, B and E):
 * the phone reads the light board list, opens a card's thread, sees a change
 * the desktop made, and afterwards its storage holds its own settings and one
 * saved board list for that desktop, and nothing else. The card's own body is
 * light and kept; its thread's texts are not, and neither is any file, graph
 * or code. Both answers are larger than one part, so the phone's split reader
 * (`rpcClient.ts` `readSplit`) is held to the desktop's `rpc_part` here.
 *
 * Run only by `app/src-tauri/src/modules/remote/link_contract.rs`, which
 * starts the desktop with a small declared part size, pairs a phone and names
 * the bridge to it in `HYLLA_DESKTOP_RPC_BRIDGE`.
 */

import { BoardReader, type BoardReadState } from "@/lib/boardReader";
import { createHyllaClient } from "@/lib/hylla";
import { BridgedNativeLink } from "@/lib/remote/bridgedNativeLink.test-support";
import { decodePhoneFrame } from "@/lib/remote/rpcFrames";
import { invoke } from "@tauri-apps/api/core";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import offline from "../../../mobile/src-tauri/defaults/phone-offline.json";
import { openRpc } from "../lib/remote/desktopContract.test-support";
import {
  boardCacheFile,
  KEY_SAVED_BOARDS,
  phoneBoardCopyStore,
} from "./boardCache";
import { installRpcLink } from "./ipc/link";
import { forgetDesktopListeners, setRemoteInvoker } from "./ipc/routes";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

// Node's own WebSocket reaches the bridge, and jsdom's `Event` breaks its
// dispatch; Tauri's IPC mock only needs `window` to be the global object.
(globalThis as { window?: unknown }).window ??= globalThis;

const bridge = process.env.HYLLA_DESKTOP_RPC_BRIDGE;

afterEach(() => {
  setRemoteInvoker(null);
  forgetDesktopListeners();
  clearMocks();
});

const DESKTOP = { fingerprint: "contract-desktop" };
/** Under the desktop's declared 20 000-character body limit, over one part. */
const CARD_BODY = "The card's own words, light enough to keep. ".repeat(400);
const THREAD_TEXT = "Words only the desktop holds. ".repeat(600);

async function settled(
  reader: BoardReader,
  until: (s: BoardReadState) => boolean,
): Promise<BoardReadState> {
  let last = reader.current;
  const stop = reader.watch((s) => {
    last = s;
  }, 60_000);
  try {
    await expect
      .poll(() => (until(last) ? true : last.error), { timeout: 20_000 })
      .toBe(true);
    return last;
  } finally {
    stop();
  }
}

describe("a board session over the real desktop", () => {
  it("leaves only the phone's settings and that desktop's light board list, read in parts", async () => {
    if (bridge === undefined) {
      throw new Error(
        "HYLLA_DESKTOP_RPC_BRIDGE is unset: this spec is run by app/src-tauri/src/modules/remote/link_contract.rs",
      );
    }
    const link = new BridgedNativeLink(bridge);
    let maxFrame = 0;
    const asked: string[] = [];
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
    };
    mockPhoneShell({
      files,
      link: {
        handle(cmd, args) {
          if (cmd === "link_send" && args instanceof Uint8Array) {
            asked.push(decodePhoneFrame(args, maxFrame).cmd);
          }
          const answered = link.handle(cmd, args);
          if (cmd === "link_open") {
            void (answered as Promise<{ max_frame: number }>).then((open) => {
              maxFrame = open.max_frame;
            });
          }
          return answered;
        },
      },
    });
    const rpc = await openRpc();
    installRpcLink(rpc);

    // The desktop's own first column: the board's columns are its to declare.
    const empty = await createHyllaClient().kanbanBoardSince({
      since: 0,
      store_id: null,
    });
    const column = empty.columns?.[0]?.name;
    expect(column).toBeTruthy();
    const made = await invoke<{ card_id: string }>("hylla_card_create", {
      request: {
        key: "contract-board",
        title: "Read lazily",
        body: CARD_BODY,
        column,
      },
    });
    const id = made.card_id;
    await invoke("hylla_card_comment", {
      request: { card_id: id, key: "contract-thread", text: THREAD_TEXT },
    });

    const store = phoneBoardCopyStore(DESKTOP);
    const reader = new BoardReader(createHyllaClient(), store);

    // The light list: the card's body, its thread's entries without texts.
    const listed = await settled(reader, (s) => s.reads >= 1);
    const light = listed.board?.free_cards.find((c) => c.id === id);
    expect(light?.body).toBe(CARD_BODY);
    expect(light?.comments.map((c) => c.body)).toEqual([""]);
    expect(listed.stale).toBe(false);

    // Opened: the whole thread is read, and held in memory only.
    const release = reader.hold(id);
    await settled(
      reader,
      (s) =>
        s.board?.free_cards.find((c) => c.id === id)?.comments[0]?.body ===
        THREAD_TEXT,
    );

    // The desktop changes the card; only the change crosses, and the copy
    // matches the desktop's digest again.
    await invoke("hylla_card_comment", {
      request: { card_id: id, key: "contract-again", text: "one more" },
    });
    reader.refresh();
    const after = await settled(
      reader,
      (s) =>
        s.reads >= 2 &&
        s.board?.free_cards.find((c) => c.id === id)?.comments.length === 2,
    );
    expect(after.error).toBeNull();
    expect(after.stale).toBe(false);
    release();

    // Both answers were larger than one part, and read in parts.
    expect(asked).toContain("rpc_split_accept");
    expect(asked.filter((c) => c === "rpc_part").length).toBeGreaterThan(2);

    await expect
      .poll(() => Object.keys(files).sort())
      .toEqual([boardCacheFile(DESKTOP), PHONE_STORE].sort());
    // Its settings: the declarations, and the list naming the one saved board.
    expect(files[PHONE_STORE]).toEqual({
      ...offline,
      [KEY_SAVED_BOARDS]: [DESKTOP.fingerprint],
    });
    const saved = JSON.stringify(files[boardCacheFile(DESKTOP)]);
    expect(saved).toContain(id);
    expect(saved).toContain(CARD_BODY);
    expect(saved).not.toContain("Words only the desktop holds.");
    expect(saved).not.toContain("one more");
    expect(
      Object.keys(files).some((f) => /\.(db|sqlite|wal|shm)$/.test(f)),
    ).toBe(false);
    rpc.close();
    // Bounded above each wait in it, so a stuck read fails naming what it saw.
  }, 90_000);
});
