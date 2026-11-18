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
  within,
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

const TARGET = { card_id: "hylla.work@main/card/rgcheck" };
const SENT_ELSEWHERE =
  "This draft was sent or removed on another device. Your text is still in this box.";

function Box({
  client,
  device,
}: {
  client: HyllaClient;
  device: string;
}): ReactElement {
  const key = `rgcheck-${device}`;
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
  [
    ...screen
      .getByTestId(`notices-${device}`)
      .querySelectorAll(":scope > [data-testid]"),
  ].map((e) => e.getAttribute("data-testid"));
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

describe("check G entropy: two devices on one card", () => {
  it("typed here, then sent and archived elsewhere, then unarchived: the clash stays until the person picks, nothing is written back unasked, and Keep it as a draft saves the words", async () => {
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
    board.archived = true;
    d.wrote();
    await waitFor(
      () =>
        expect(notices("mac")).toEqual(["draft-clash", "draft-card-archived"]),
      { timeout: 3000 },
    );
    board.archived = false;
    d.wrote();
    await pause(1500);
    expect(box("mac").value).toBe("Begun, and more");
    expect(notices("mac")).toContain("draft-clash");
    expect(board.read(TARGET)).toBeUndefined();
    fireEvent.click(
      within(screen.getByTestId("notices-mac")).getByRole("button", {
        name: "Keep it as a draft",
      }),
    );
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Begun, and more"),
      { timeout: 3000 },
    );
    expect(box("mac").value).toBe("Begun, and more");
    expect(notices("mac")).toEqual([]);
  });

  it("offline here while the other device sends, then back: the clash says it was sent elsewhere, and the words stay", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    board.away = true;
    fireEvent.change(box("mac"), { target: { value: "Begun, offline" } });
    await waitFor(() => expect(notices("mac")).toEqual(["draft-unsaved"]), {
      timeout: 3000,
    });
    board.deleteDraft(TARGET);
    d.wrote();
    board.away = false;
    await waitFor(
      () =>
        expect(
          screen.queryByTestId("draft-clash")?.textContent ?? "",
        ).toContain(SENT_ELSEWHERE),
      { timeout: 8000 },
    );
    expect(box("mac").value).toBe("Begun, offline");
    expect(board.read(TARGET)).toBeUndefined();
  }, 15_000);

  it("offline here while the other device sends and archives, then back: told it was sent, and why nothing is kept, the words staying", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    board.away = true;
    fireEvent.change(box("mac"), { target: { value: "Begun, offline" } });
    await waitFor(() => expect(notices("mac")).toEqual(["draft-unsaved"]), {
      timeout: 3000,
    });
    board.deleteDraft(TARGET);
    board.archived = true;
    d.wrote();
    board.away = false;
    await waitFor(
      () =>
        expect(notices("mac")).toEqual(["draft-clash", "draft-card-archived"]),
      { timeout: 8000 },
    );
    expect(screen.queryByTestId("draft-clash")?.textContent).toContain(
      SENT_ELSEWHERE,
    );
    expect(box("mac").value).toBe("Begun, offline");
  }, 15_000);

  it("opened and closed fast five times while typing: every word stays and reaches the board", async () => {
    const { board, d } = oneDesktop(null);
    let typed = "";
    for (let i = 0; i < 5; i += 1) {
      const view = render(
        <>
          <Watch client={d.client} />
          <Box client={d.client} device="mac" />
        </>,
      );
      await waitFor(() => expect(box("mac").value).toBe(typed));
      typed = `${typed}word${i} `;
      fireEvent.change(box("mac"), { target: { value: typed } });
      view.unmount();
    }
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe(typed));
    await waitFor(() => expect(board.read(TARGET)?.text).toBe(typed), {
      timeout: 4000,
    });
    expect(notices("mac")).toEqual([]);
  }, 15_000);

  it("deleted on the other device while typing here: said deleted, the words stay, and no save is tried after", async () => {
    const { board, d } = oneDesktop("Begun");
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    board.deleteCard();
    d.wrote();
    fireEvent.change(box("mac"), { target: { value: "Begun, as it went" } });
    await waitFor(() => expect(notices("mac")).toEqual(["draft-card-gone"]), {
      timeout: 3000,
    });
    const saves = d.calls("hylla_draft_save").length;
    fireEvent.change(box("mac"), {
      target: { value: "Begun, as it went, and on" },
    });
    await pause(1500);
    expect(d.calls("hylla_draft_save").length).toBe(saves);
    expect(box("mac").value).toBe("Begun, as it went, and on");
  });

  it("sent here while an archived refusal's look at the draft is still on its way: the box stays empty, says nothing, and the sent words never come back", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const answers = board.answers();
    const get = answers.hylla_draft_get as (
      a: Record<string, unknown>,
    ) => unknown;
    let holding = false;
    let release: (() => void) | null = null;
    const d = desktop({
      ...answers,
      // The look after a refusal reads the draft as it stood, then answers
      // late, as a slow link does.
      hylla_draft_get: async (args) => {
        const now = get(args);
        if (holding)
          await new Promise<void>((r) => {
            release = r;
          });
        return now;
      },
      hylla_kanban_board: () => emptyBoard(),
    });
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} device="mac" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    board.archived = true;
    holding = true;
    fireEvent.change(box("mac"), { target: { value: "Begun, and more" } });
    await waitFor(() => expect(release).not.toBe(null), { timeout: 3000 });
    holding = false;
    board.archived = false;
    fireEvent.click(screen.getByRole("button", { name: "Send on mac" }));
    await pause(300);
    act(() => (release as unknown as () => void)());
    await pause(1500);
    expect(box("mac").value).toBe("");
    expect(notices("mac")).toEqual([]);
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("sent, archived and unarchived on the other device while this one rests: this box keeps the words, says only that they were sent, and empties when asked", async () => {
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
    fireEvent.click(screen.getByRole("button", { name: "Send on phone" }));
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    board.archived = true;
    d.wrote();
    await pause(800);
    board.archived = false;
    d.wrote();
    await waitFor(() => expect(notices("mac")).toEqual(["draft-clash"]), {
      timeout: 3000,
    });
    await pause(800);
    expect(box("mac").value).toBe("Begun");
    expect(notices("mac")).toEqual(["draft-clash"]);
    expect(screen.getByTestId("draft-clash").textContent).toContain(
      SENT_ELSEWHERE,
    );
    expect(notices("phone")).toEqual([]);
    expect(board.read(TARGET)).toBeUndefined();
    fireEvent.click(
      within(screen.getByTestId("notices-mac")).getByRole("button", {
        name: "Clear this box",
      }),
    );
    await waitFor(() => expect(box("mac").value).toBe(""));
    expect(notices("mac")).toEqual([]);
  });
});
