// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { UpdatingNotice } from "./UpdatingNotice";

/** Unmounts, then lets each listener's unlisten reach the mock before it goes. */
async function unmountAll() {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
}

afterEach(unmountAll);

/** The desktop as the webview reaches it, recording each command asked. */
function desktop(asked: string[]) {
  mockIPC(
    (cmd) => {
      asked.push(cmd);
      if (cmd === "app_updating_shown") return null;
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
}

describe("UpdatingNotice", () => {
  it("shows nothing until an update quits the app", async () => {
    const asked: string[] = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice />);
    });
    expect({
      notice: screen.queryByTestId("updating-notice"),
      asked,
    }).toEqual({ notice: null, asked: [] });
  });

  it("says Hylla is updating and the terminals keep running, then tells the app it showed", async () => {
    const asked: string[] = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice />);
    });
    // The literal `src-tauri/src/update_now.rs` emits, so a rename fails here.
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    const status = screen.getByRole("status");
    await waitFor(() => expect(asked).toContain("app_updating_shown"));
    expect({
      text: status.textContent,
      live: status.getAttribute("aria-live"),
      asked,
    }).toEqual({
      text: "Updating Hylla…Your terminals keep running.Hylla opens again when the update is in.",
      live: "assertive",
      asked: ["app_updating_shown"],
    });
  });
});
