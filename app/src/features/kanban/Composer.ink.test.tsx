// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { INK_AVAILABLE, INK_WRITE } from "@/features/ink/handwriting";
import type { SavedAttachment } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import { desktop } from "./desktop.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
});

afterEach(() => {
  cleanup();
  clearMocks();
  useWorkingFolder.getState().set(null);
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function open(device = "iPad") {
  vi.stubEnv("MODE", "mobile");
  vi.stubGlobal(
    "navigator",
    Object.create(window.navigator, {
      platform: { value: device },
      maxTouchPoints: { value: 5 },
    }),
  );
  useWorkingFolder.getState().set("/work/hylla/app");
  const d = desktop(
    {
      [INK_AVAILABLE]: () => true,
      [INK_WRITE]: () => ({ text: "written" }),
    },
    { events: true },
  );
  answerAttachments(new FakeAttachments("/work/hylla", true));
  const onSend = vi.fn();
  function Host() {
    const [text, setText] = useState("Before selected after");
    const [files, setFiles] = useState<SavedAttachment[]>([]);
    return (
      <Composer
        client={d.client}
        testId="composer"
        label="Comment"
        text={text}
        setText={setText}
        files={files}
        setFiles={setFiles}
        filesLabel="Files to send"
        filesTestId="composer-files"
        sending={false}
        sendable
        sendLabel="Send"
        onSend={onSend}
        previewOf="your comment"
        previewUnder={3}
        maxLines={6}
      />
    );
  }
  render(<Host />);
  return { d, onSend };
}

describe("handwriting in the real Composer", () => {
  it("replaces the selection with editable text without sending", async () => {
    const { d, onSend } = open();
    const box = screen.getByRole("textbox", {
      name: "Comment",
    }) as HTMLTextAreaElement;
    box.focus();
    box.setSelectionRange(7, 15);
    fireEvent.select(box);
    fireEvent.click(
      await screen.findByRole("button", { name: /write by hand/i }),
    );
    await waitFor(() => expect(box.value).toBe("Before written after"));
    expect(box.selectionStart).toBe(14);
    expect(box.selectionEnd).toBe(14);
    expect(box.readOnly).toBe(false);
    expect(onSend).not.toHaveBeenCalled();
    expect(d.calls(INK_WRITE)).toHaveLength(1);
  });

  it("offers no ink entry or native call on iPhone", async () => {
    const { d } = open("iPhone");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByRole("button", { name: /write by hand/i })).toBeNull();
    expect(d.calls(INK_AVAILABLE)).toEqual([]);
    expect(d.calls(INK_WRITE)).toEqual([]);
  });
});
