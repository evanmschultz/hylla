// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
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

type Asked = { cmd: string; args: unknown }[];

/** The desktop as the webview reaches it, recording each update answer. */
function desktop(asked: Asked) {
  mockIPC(
    (cmd, args) => {
      if (cmd === "app_update_answer") {
        asked.push({ cmd, args });
        return null;
      }
      if (cmd.startsWith("plugin:event|")) return null;
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
}

const answers = (asked: Asked) => asked.map((a) => a.args);

describe("UpdatingNotice", () => {
  it("shows nothing until an update asks to quit the app", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice />);
    });
    expect({
      notice: screen.queryByTestId("updating-notice"),
      waiting: screen.queryByTestId("update-waiting"),
      asked,
    }).toEqual({ notice: null, waiting: null, asked: [] });
  });

  it("names who asked, says the terminals keep running, then tells the app it showed", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice dirtyEditors={0} />);
    });
    // The literal `src-tauri/src/update_now.rs` emits, so a rename fails here.
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    const status = screen.getByRole("status");
    await waitFor(() => expect(asked).toHaveLength(1));
    expect({
      text: status.textContent,
      live: status.getAttribute("aria-live"),
      answers: answers(asked),
    }).toEqual({
      text: "Updating Hylla…Asked by stable-install (pid 7).Your terminals keep running.Hylla opens again when the update is in.",
      live: "assertive",
      answers: [{ answer: "shown" }],
    });
  });

  it("with files unsaved, holds the update, waits while they are saved, then goes on", async () => {
    const asked: Asked = [];
    desktop(asked);
    const view = await act(async () =>
      render(<UpdatingNotice dirtyEditors={2} />),
    );
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    await waitFor(() => expect(asked).toHaveLength(1));
    const waiting = screen.getByRole("region", {
      name: "Hylla wants to update",
    });
    const held = {
      text: screen.getByRole("status").textContent,
      covered: screen.queryByTestId("updating-notice"),
      answers: answers(asked),
      inside: waiting.contains(screen.getByRole("button", { name: "Not now" })),
    };
    // One saved: still waiting, and the count says so.
    view.rerender(<UpdatingNotice dirtyEditors={1} />);
    const oneLeft = screen.getByRole("status").textContent;
    view.rerender(<UpdatingNotice dirtyEditors={0} />);
    await waitFor(() => expect(asked).toHaveLength(2));
    expect({
      held,
      oneLeft,
      now: screen.getByTestId("updating-notice") !== null,
      answers: answers(asked),
    }).toEqual({
      held: {
        text: "Asked by stable-install (pid 7).2 files have unsaved changes.Save them, and the update goes on.Your terminals keep running.",
        covered: null,
        answers: [{ answer: "held", unsaved: 2 }],
        inside: true,
      },
      oneLeft:
        "Asked by stable-install (pid 7).1 file has unsaved changes.Save them, and the update goes on.Your terminals keep running.",
      now: true,
      answers: [{ answer: "held", unsaved: 2 }, { answer: "shown" }],
    });
  });

  it("lets the person say not now, which calls the update off and keeps every file", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice dirtyEditors={1} />);
    });
    await act(async () => {
      await emit("hylla:updating", "an agent's install");
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    });
    await waitFor(() => expect(asked).toHaveLength(2));
    expect({
      waiting: screen.queryByTestId("update-waiting"),
      notice: screen.queryByTestId("updating-notice"),
      answers: answers(asked),
    }).toEqual({
      waiting: null,
      notice: null,
      answers: [{ answer: "held", unsaved: 1 }, { answer: "declined" }],
    });
  });

  it("takes the notice down when the app calls the update off", async () => {
    const asked: Asked = [];
    desktop(asked);
    await act(async () => {
      render(<UpdatingNotice dirtyEditors={3} />);
    });
    await act(async () => {
      await emit("hylla:updating", "stable-install (pid 7)");
    });
    expect(screen.queryByTestId("update-waiting")).not.toBeNull();
    // The literal `src-tauri/src/update_now.rs` emits.
    await act(async () => {
      await emit(
        "hylla:update-called-off",
        "the program that asked stopped waiting",
      );
    });
    expect(screen.queryByTestId("update-waiting")).toBeNull();
  });
});
