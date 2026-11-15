// @vitest-environment jsdom

import { useFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, LinkRequest } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { type ReactElement, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useBoardDraft } from "./boardDraft";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { DraftConflict } from "./boardDraftNotices";
import { desktop } from "./desktop.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

// Two devices on one card, each its own box and its own copy, one desktop
// between them whose mark moves only when the board is written.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
});

const TARGET = { card_id: "hylla.work@main/card/rfcheck" };
const SENT_ELSEWHERE =
  "This draft was sent or removed on another device. Your text is still in this box.";

function Box({
  client,
  device,
}: {
  client: HyllaClient;
  device: string;
}): ReactElement {
  const key = `rfcheck-${device}`;
  const [text, setText, textSent] = useFieldDraft(key);
  const [to, setTo] = useState<string[]>([]);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const draft = useBoardDraft({
    client,
    target: TARGET,
    key,
    text,
    setText,
    to,
    setTo,
    links,
    setLinks,
  });
  return (
    <div data-testid={`device-${device}`}>
      <textarea
        aria-label={`Comment on ${device}`}
        value={text}
        onChange={(e) => setText(e.target.value)}
      />
      <button
        type="button"
        onClick={() => {
          textSent();
          setText("");
          void draft.sent();
        }}
      >
        {`Send on ${device}`}
      </button>
      <div data-testid={`notices-${device}`}>
        <DraftConflict draft={draft} />
      </div>
    </div>
  );
}

function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

const box = (device: string) =>
  screen.getByRole("textbox", {
    name: `Comment on ${device}`,
  }) as HTMLTextAreaElement;
const notices = (device: string) =>
  screen
    .getByTestId(`notices-${device}`)
    .querySelector("[data-testid]")
    ?.getAttribute("data-testid") ?? null;
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

function oneDesktop(start: string | null) {
  const board = new DraftBoard();
  if (start !== null) board.put(TARGET, start);
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  return { board, d };
}

describe("check F entropy: two devices, the mark moving only on writes", () => {
  it("typed here, then sent and archived on the other device: this box says the draft was sent elsewhere, not only that the card is archived", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    fireEvent.change(box("mac"), { target: { value: "Begun, and more" } });
    // The other device sends what it had, then archives the card, before
    // this box's save lands.
    board.deleteDraft(TARGET);
    board.archived = true;
    d.wrote();
    await pause(2000);
    expect(box("mac").value).toBe("Begun, and more");
    // As on a card not archived: the clash says the draft was sent or
    // removed elsewhere, so "Begun" is not sent a second time unknowingly.
    expect(screen.queryByTestId("draft-clash")?.textContent).toContain(
      SENT_ELSEWHERE,
    );
    // And beside it, why nothing typed here is kept on the board yet.
    expect(screen.queryByTestId("draft-card-archived")).not.toBe(null);
    expect(box("mac").value).toBe("Begun, and more");
  });

  it("control: typed here, then sent on the other device, the card not archived: the clash shows", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    fireEvent.change(box("mac"), { target: { value: "Begun, and more" } });
    board.deleteDraft(TARGET);
    d.wrote();
    await pause(2000);
    expect(box("mac").value).toBe("Begun, and more");
    expect(screen.queryByTestId("draft-clash")?.textContent).toContain(
      SENT_ELSEWHERE,
    );
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
  });

  it("both devices send at once: no draft is left, and both boxes are empty with no clash", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
        <Box client={d.client} device="phone" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    await waitFor(() => expect(box("phone").value).toBe("Begun"));
    act(() => {
      fireEvent.click(screen.getByRole("button", { name: "Send on mac" }));
      fireEvent.click(screen.getByRole("button", { name: "Send on phone" }));
    });
    await pause(1500);
    expect(board.read(TARGET)).toBeUndefined();
    expect(box("mac").value).toBe("");
    expect(box("phone").value).toBe("");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("sent on one device while the other types: the typed words stay there and the clash shows, and nothing is written back as a draft", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
        <Box client={d.client} device="phone" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    await waitFor(() => expect(box("phone").value).toBe("Begun"));
    fireEvent.change(box("phone"), {
      target: { value: "Begun, on the phone" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send on mac" }));
    await pause(2000);
    expect(box("mac").value).toBe("");
    expect(box("phone").value).toBe("Begun, on the phone");
    expect(notices("phone")).toBe("draft-clash");
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("sent on one device while the other rests: the other keeps the words and the clash asks, nothing written back", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
        <Box client={d.client} device="phone" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    await waitFor(() => expect(box("phone").value).toBe("Begun"));
    fireEvent.click(screen.getByRole("button", { name: "Send on mac" }));
    await waitFor(() => expect(notices("phone")).toBe("draft-clash"), {
      timeout: 3000,
    });
    expect(box("phone").value).toBe("Begun");
    expect(notices("mac")).toBe(null);
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("sent here, then archived here: the box stays empty and says nothing of an archive", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    fireEvent.click(screen.getByRole("button", { name: "Send on mac" }));
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    board.archived = true;
    d.wrote();
    await pause(1500);
    expect(box("mac").value).toBe("");
    expect(notices("mac")).toBe(null);
  });

  it("archived while the other device types, then unarchived: the typed words are saved, nothing lost", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="phone" />
      </>,
    );
    await waitFor(() => expect(box("phone").value).toBe("Begun"));
    board.archived = true;
    d.wrote();
    fireEvent.change(box("phone"), {
      target: { value: "Begun, while archived" },
    });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    board.archived = false;
    d.wrote();
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Begun, while archived"),
      { timeout: 3000 },
    );
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
    expect(box("phone").value).toBe("Begun, while archived");
  });
});
