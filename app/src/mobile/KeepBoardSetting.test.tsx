// @vitest-environment jsdom

/**
 * The owner's choice of what the phone keeps of the board, through the
 * phone shell's own store files (`phoneShell.test-support`).
 */

import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import offline from "../../../mobile/src-tauri/defaults/phone-offline.json";
import {
  boardCacheFile,
  KEY_APPLETS,
  KEY_BOARD_LIST,
  phoneBoardCopyStore,
} from "./boardCache";
import { KEEP_BOARD_TITLE, KeepBoardSetting } from "./KeepBoardSetting";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

afterEach(() => {
  cleanup();
  phoneBoardCopyStore(null);
  clearMocks();
  vi.restoreAllMocks();
});

const DESKTOP = { fingerprint: "ab12" };

async function shown() {
  render(<KeepBoardSetting />);
  const toggle = await screen.findByRole("switch", { name: KEEP_BOARD_TITLE });
  await waitFor(() => expect(toggle.getAttribute("aria-busy")).toBe("false"));
  return toggle;
}

describe("Keep the board list on this phone", () => {
  it("shows the declaration, and turned off saves it and deletes the saved board at once", async () => {
    const files: Record<string, Record<string, unknown>> = {
      [PHONE_STORE]: { ...offline },
      [boardCacheFile(DESKTOP)]: { board: { copy: { at: 1 }, savedAt: "x" } },
    };
    mockPhoneShell({ files });
    phoneBoardCopyStore(DESKTOP);
    const toggle = await shown();
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(toggle.getAttribute("aria-describedby")).toBeTruthy();

    fireEvent.click(toggle);
    await waitFor(() =>
      expect(files[PHONE_STORE]?.[KEY_BOARD_LIST]).toBe(false),
    );
    await waitFor(() => expect(files[boardCacheFile(DESKTOP)]).toEqual({}));
    expect(toggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(toggle);
    await waitFor(() =>
      expect(files[PHONE_STORE]?.[KEY_BOARD_LIST]).toBe(true),
    );
  });

  it("a declaration this build cannot honour is said in full, never shown as off", async () => {
    mockPhoneShell({
      files: { [PHONE_STORE]: { ...offline, [KEY_APPLETS]: ["notes"] } },
    });
    const toggle = await shown();
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain(KEY_APPLETS);
  });

  it("a choice that cannot be saved is put back and said", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    mockPhoneShell({
      files: { [PHONE_STORE]: { ...offline } },
      answer: (cmd) => {
        if (cmd === "plugin:store|save") throw new Error("disk full");
        return undefined;
      },
    });
    const toggle = await shown();
    fireEvent.click(toggle);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Couldn't save");
    expect(toggle.getAttribute("aria-checked")).toBe("true");
  });
});
