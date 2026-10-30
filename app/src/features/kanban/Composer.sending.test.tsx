// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import { desktop } from "./desktop.test-support";

// The composer, its "+" and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock, as in `NewCard.test.tsx`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  clearMocks();
  useWorkingFolder.getState().set(null);
});

/**
 * A caller that says Send may be pressed whatever is on its way: the
 * composer itself must still send nothing while a send is (`sending`). Every
 * caller today folds its own `!sending` into `sendable`; this one does not.
 */
function open(sending: boolean, setText: (text: string) => void = () => {}) {
  // With events: the "+" listens for files dropped on the window.
  const d = desktop({}, { events: true });
  answerAttachments(new FakeAttachments("/work/hylla", true));
  const onSend = vi.fn();
  render(
    <Composer
      client={d.client}
      testId="composer"
      label="Comment"
      text="Hello"
      setText={setText}
      files={[]}
      setFiles={() => {}}
      filesLabel="Files to send"
      filesTestId="composer-files"
      sending={sending}
      sendable
      sendLabel={sending ? "Sending…" : "Send"}
      onSend={onSend}
      previewOf="your comment"
      previewUnder={3}
      maxLines={6}
    />,
  );
  return {
    onSend,
    send: screen.getByRole("button", { name: sending ? "Sending…" : "Send" }),
    box: screen.getByRole("textbox", { name: "Comment" }),
    form: screen.getByTestId("composer"),
  };
}

describe("Send while a send is on its way", () => {
  it("sends nothing by a press, Ctrl+Enter or the form's submit, though the caller says it may", () => {
    const { onSend, send, box, form } = open(true);
    // Still pressable, so a second press lands on it and not on what is under
    // it; it only says the send is on its way.
    expect(send).toHaveProperty("disabled", false);
    expect(send.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(send);
    fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
    fireEvent.keyDown(box, { key: "Enter", metaKey: true });
    fireEvent.submit(form);
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends once a press with nothing on its way, the same caller", () => {
    const { onSend, send } = open(false);
    fireEvent.click(send);
    expect(onSend).toHaveBeenCalledTimes(1);
  });
});

describe("Undo and Redo in a box that holds no links", () => {
  it("take the text back as any edit does", () => {
    const setText = vi.fn();
    const { box } = open(false, setText);
    for (const inputType of ["historyUndo", "historyRedo"]) {
      setText.mockClear();
      fireEvent.input(box, { target: { value: "Hell" }, inputType });
      expect(setText).toHaveBeenLastCalledWith("Hell");
    }
  });
});
