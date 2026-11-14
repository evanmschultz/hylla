// @vitest-environment jsdom

/**
 * The saved board at a sign-out the phone cannot name the computer for. A
 * damaged pairing hides the computer's fingerprint, and the saved board's file
 * is named by it: the phone finds the file by its own list of saved boards,
 * and by the kept computer names, or says on the screen what may stay.
 */

import type { BoardCopy } from "@/lib/boardSync";
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import offline from "../../../mobile/src-tauri/defaults/phone-offline.json";
// Transforms the graph each spec re-imports while collecting, where no test
// timeout runs; cold, it costs seconds under load inside the first spec.
import "./MobileApp";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

const PINNED = { host: "192.168.1.20:4953", fingerprint: "ab12-cd34-ef56" };
const OLD_WORDS = "Words only the old computer's board holds.";
const copyAt = (at: number) =>
  ({ at, words: OLD_WORDS }) as unknown as BoardCopy;
const BOARD_FILE = "board-cache.ab12-cd34-ef56.json";
const BOARD_TITLE = "Hylla could not delete the saved board from that computer";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.resetModules();
});

type Files = Record<string, Record<string, unknown>>;

/** The phone shell over `files`, with `link` as its native link. */
function mockPhone(
  files: Files,
  link: FakeNativeLink,
  refuse?: (cmd: string) => boolean,
): void {
  mockPhoneShell({
    files,
    link,
    answer: (cmd) => {
      if (refuse?.(cmd)) throw new Error("the disk is locked");
      // A paired app dials the computer at once; it is not reachable here.
      if (cmd === "link_open") return new Promise(() => {});
      if (cmd === "plugin:app|name") return "Hylla Dev";
      // The phone's markup folder, empty: a sign-out lists it to delete it.
      if (cmd === "markup_pending") return [];
      return undefined;
    },
  });
}

/**
 * The app as a fresh launch loads it, with a copy of the computer's board
 * saved first through the phone's own board store, as the board reader does.
 */
async function launchWithSavedBoard() {
  vi.resetModules();
  const { MobileApp } = await import("./MobileApp");
  const { phoneBoardCopyStore } = await import("./boardCache");
  await phoneBoardCopyStore(PINNED)?.save(
    copyAt(1),
    "2026-11-13T00:00:00.000Z",
  );
  phoneBoardCopyStore(null);
  return MobileApp;
}

function damaged(): FakeNativeLink {
  const link = new FakeNativeLink();
  link.refuseStatus = "stored desktop pin is unreadable; forget the link";
  return link;
}

/** Taps Forget link and pair again on the damaged pairing, then confirms. */
async function forgetDamagedLink(): Promise<void> {
  fireEvent.click(
    await screen.findByRole("button", { name: /forget link and pair again/i }),
  );
  fireEvent.click(
    within(screen.getByRole("alertdialog")).getByRole("button", {
      name: "Forget link and pair again",
    }),
  );
  await screen.findByLabelText(/pairing link/i);
}

/**
 * Waits for the whole sign-out: the kept names go after the board's notice is
 * said, so a notice that does not show by then never shows.
 */
async function signedOut(files: Files): Promise<void> {
  await waitFor(() =>
    expect(files[PHONE_STORE]?.computer_names).toBeUndefined(),
  );
}

const MAY_STAY_EARLIER =
  "It may stay on this device. Hylla cannot tell whether an earlier version saved a board here.";

/** A board an earlier build saved: the phone's list does not name it. */
const EARLIER_BOARD = { "board.with_adds": { copy: copyAt(1), savedAt: "x" } };

describe("the saved board at the forget of a damaged pairing", () => {
  it("is deleted, though the pairing no longer names the computer", async () => {
    // A name kept for another computer, gone only once the sign-out is done.
    const files: Files = {
      [PHONE_STORE]: { ...offline, computer_names: { elsewhere: "Old Mac" } },
    };
    const link = damaged();
    mockPhone(files, link);
    const MobileApp = await launchWithSavedBoard();
    expect(JSON.stringify(files[BOARD_FILE])).toContain(OLD_WORDS);

    render(<MobileApp />);
    await forgetDamagedLink();
    await signedOut(files);

    expect([
      files[BOARD_FILE],
      screen.queryByTestId("left-board"),
      files[PHONE_STORE]?.saved_boards,
    ]).toEqual([{}, null, []]);
  });

  it("is deleted when saved before the phone listed saved boards, found by the computer's kept name, and says another may stay", async () => {
    const files: Files = {
      [PHONE_STORE]: {
        ...offline,
        computer_names: { [PINNED.fingerprint]: "Studio Mac" },
      },
      [BOARD_FILE]: EARLIER_BOARD,
    };
    const link = damaged();
    mockPhone(files, link);
    vi.resetModules();
    const { MobileApp } = await import("./MobileApp");

    render(<MobileApp />);
    await forgetDamagedLink();

    const notice = await screen.findByTestId("left-board");
    expect([files[BOARD_FILE], notice.textContent]).toEqual([
      {},
      expect.stringContaining(MAY_STAY_EARLIER),
    ]);
  });

  it("says it may stay when an earlier version may have saved it and no name finds it", async () => {
    const files: Files = {
      [PHONE_STORE]: { ...offline },
      [BOARD_FILE]: EARLIER_BOARD,
    };
    const link = damaged();
    mockPhone(files, link);
    vi.resetModules();
    const { MobileApp } = await import("./MobileApp");

    render(<MobileApp />);
    await forgetDamagedLink();

    const notice = await screen.findByTestId("left-board");
    expect(notice.textContent).toContain(MAY_STAY_EARLIER);
  });

  it("says nothing stays when the phone lists its saved boards and the kept name finds the board", async () => {
    const files: Files = {
      [PHONE_STORE]: {
        ...offline,
        saved_boards: [],
        computer_names: { [PINNED.fingerprint]: "Studio Mac" },
      },
      [BOARD_FILE]: EARLIER_BOARD,
    };
    const link = damaged();
    mockPhone(files, link);
    vi.resetModules();
    const { MobileApp } = await import("./MobileApp");

    render(<MobileApp />);
    await forgetDamagedLink();
    await signedOut(files);

    expect([files[BOARD_FILE], screen.queryByTestId("left-board")]).toEqual([
      {},
      null,
    ]);
  });

  it("says on the screen that the saved board stays when its delete fails", async () => {
    const files: Files = { [PHONE_STORE]: { ...offline } };
    const link = damaged();
    let refusing = false;
    mockPhone(files, link, (cmd) => refusing && cmd === "plugin:store|clear");
    const MobileApp = await launchWithSavedBoard();

    render(<MobileApp />);
    refusing = true;
    await forgetDamagedLink();

    const notice = await screen.findByTestId("left-board");
    expect([
      within(notice).getByText(BOARD_TITLE) !== null,
      notice.textContent,
      JSON.stringify(files[BOARD_FILE]),
    ]).toEqual([
      true,
      expect.stringMatching(/It stays on this device\. the disk is locked/),
      expect.stringContaining(OLD_WORDS),
    ]);
  });

  it("says the saved board may stay when the phone cannot read which boards it saved", async () => {
    const files: Files = {
      [PHONE_STORE]: { ...offline, saved_boards: "not a list" },
    };
    const link = damaged();
    mockPhone(files, link);
    vi.resetModules();
    const { MobileApp } = await import("./MobileApp");

    render(<MobileApp />);
    await forgetDamagedLink();

    const notice = await screen.findByTestId("left-board");
    expect(notice.textContent).toContain(
      "It may stay on this device. Hylla could not read which computers it saved boards for: its list of saved boards is damaged",
    );
    expect(notice.textContent).not.toContain("not a list");
  });
});

describe("the saved board at Forget computer, with the computer known", () => {
  it("is deleted, and leaves no entry in the phone's list of saved boards", async () => {
    const files: Files = { [PHONE_STORE]: { ...offline } };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone(files, link);
    const MobileApp = await launchWithSavedBoard();
    const listed = structuredClone(files[PHONE_STORE]?.saved_boards);

    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);
    fireEvent.click(screen.getByRole("button", { name: /^connecting$/i }));
    fireEvent.click(screen.getByRole("button", { name: /forget computer/i }));
    fireEvent.click(
      within(screen.getByRole("alertdialog")).getByRole("button", {
        name: "Forget computer",
      }),
    );
    await screen.findByLabelText(/pairing link/i);

    await waitFor(() =>
      expect([files[BOARD_FILE], files[PHONE_STORE]?.saved_boards]).toEqual([
        {},
        [],
      ]),
    );
    expect([
      listed,
      files[PHONE_STORE]?.saved_boards,
      screen.queryByTestId("left-board"),
    ]).toEqual([[PINNED.fingerprint], [], null]);
  });
});
