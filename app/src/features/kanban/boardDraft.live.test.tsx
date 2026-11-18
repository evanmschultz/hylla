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

// Hylla's own client and board reader run for real; the desktop answers
// through Tauri's IPC mock, its draft store kept by `DraftBoard`.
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

const TARGET = { card_id: "hylla.work@main/card/live" };

/** This device's comment box, open on the card. */
function Box({ client }: { client: HyllaClient }): ReactElement {
  const key = "live-mac";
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
    <div>
      <textarea
        aria-label="Comment"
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
        Send
      </button>
      <DraftConflict draft={draft} />
    </div>
  );
}

/** The board's own reader, polling as the board page's does. */
function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

/** This box open on `start`, with the board's reader running beside it. */
async function open(start: string) {
  const board = new DraftBoard();
  const first = board.put(TARGET, start);
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  const view = render(
    <>
      <Watch client={d.client} />
      <Box client={d.client} />
    </>,
  );
  await waitFor(() => expect(box().value).toBe(start));
  /** Stops the board's reader, so only the box's own typing saves. */
  const unwatch = () =>
    view.rerender(
      <>
        {null}
        <Box client={d.client} />
      </>,
    );
  return { board, d, first, unwatch };
}

describe("an open draft box hears what another device did", () => {
  it("sent elsewhere while this box rests: the words stay, and the clash asks", async () => {
    const { board } = await open("Sent on the phone");
    board.deleteDraft(TARGET);
    const clash = await screen.findByTestId(
      "draft-clash",
      {},
      { timeout: 3000 },
    );
    expect(clash.textContent).toContain(
      "This draft was sent or removed on another device. Your text is still in this box.",
    );
    // Nothing is written back until the person chooses.
    await pause(800);
    expect(board.read(TARGET)).toBeUndefined();
    expect(box().value).toBe("Sent on the phone");
  });

  it("sent elsewhere while this device types: its words stay, and the clash says so", async () => {
    const { board } = await open("Begun");
    fireEvent.change(box(), { target: { value: "Begun, and more here" } });
    board.deleteDraft(TARGET);
    const clash = await screen.findByTestId(
      "draft-clash",
      {},
      { timeout: 3000 },
    );
    expect(clash.textContent).toContain(
      "This draft was sent or removed on another device. Your text is still in this box.",
    );
    expect(box().value).toBe("Begun, and more here");
    await pause(800);
    expect(box().value).toBe("Begun, and more here");
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("the card deleted elsewhere while this box rests: the words stay, and the person is told", async () => {
    const { board } = await open("Words on a card about to go");
    board.deleteCard();
    await screen.findByTestId("draft-card-gone", {}, { timeout: 3000 });
    expect(box().value).toBe("Words on a card about to go");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("cleared elsewhere while this box rests: the words stay until the person clears them here too", async () => {
    const { board, d } = await open("Thrown away on the iPad");
    const read = board.read(TARGET);
    expect(read).toBeDefined();
    // As the iPad's clear does: removed over the version it read.
    await d.client.kanbanDraftClear(TARGET, read?.version ?? "");
    await screen.findByTestId("draft-clash", {}, { timeout: 3000 });
    expect(box().value).toBe("Thrown away on the iPad");
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    await waitFor(() => expect(box().value).toBe(""));
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a newer save elsewhere while this box rests: the newer words open here", async () => {
    const { board } = await open("First words");
    board.put(TARGET, "Newer words from the phone");
    await waitFor(
      () => expect(box().value).toBe("Newer words from the phone"),
      {
        timeout: 3000,
      },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    // Taken as the version it is: this box's next save goes on over it.
    fireEvent.change(box(), {
      target: { value: "Newer words from the phone, and the Mac's" },
    });
    await waitFor(
      () =>
        expect(board.read(TARGET)?.text).toBe(
          "Newer words from the phone, and the Mac's",
        ),
      { timeout: 3000 },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a first draft started elsewhere opens in a box open with nothing in it", async () => {
    const board = new DraftBoard();
    const d = desktop({
      ...board.answers(),
      hylla_kanban_board: () => emptyBoard(),
    });
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() =>
      expect(d.calls("hylla_draft_get").length).toBeGreaterThan(0),
    );
    expect(box().value).toBe("");
    board.put(TARGET, "Begun on the phone");
    await waitFor(() => expect(box().value).toBe("Begun on the phone"), {
      timeout: 3000,
    });
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a box emptied here takes the other device's newer words, as the box opening does", async () => {
    const { board } = await open("Words to clear");
    // Spaces are no words to keep.
    fireEvent.change(box(), { target: { value: "   " } });
    board.put(TARGET, "Newer words from the phone");
    await waitFor(
      () => expect(box().value).toBe("Newer words from the phone"),
      {
        timeout: 3000,
      },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a newer save elsewhere while this device types: both texts show, neither lost", async () => {
    const { board } = await open("First words");
    fireEvent.change(box(), { target: { value: "First words, typed here" } });
    board.put(TARGET, "Newer words from the phone");
    const clash = await screen.findByTestId(
      "draft-clash",
      {},
      { timeout: 3000 },
    );
    expect(clash.textContent).toContain("Newer words from the phone");
    expect(box().value).toBe("First words, typed here");
    await pause(800);
    expect(board.read(TARGET)?.text).toBe("Newer words from the phone");
    expect(box().value).toBe("First words, typed here");
  });

  it("an archived card refuses the save in plain words, keeps the words, and saves once unarchived", async () => {
    const { board, d, unwatch } = await open("Before the archive");
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Typed on an archived card" } });
    const said = await screen.findByTestId(
      "draft-card-archived",
      {},
      { timeout: 3000 },
    );
    expect(said.textContent).toBe(
      "This card is archived. Unarchive it to keep writing.",
    );
    expect(box().value).toBe("Typed on an archived card");
    expect(board.read(TARGET)?.text).toBe("Before the archive");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    // More typing is kept here while the card stays archived.
    fireEvent.change(box(), {
      target: { value: "Typed on an archived card, more" },
    });
    await pause(1200);
    expect(box().value).toBe("Typed on an archived card, more");
    expect(board.read(TARGET)?.text).toBe("Before the archive");
    expect(screen.getByTestId("draft-card-archived")).toBeTruthy();
    expect(d.calls("hylla_draft_save").length).toBeGreaterThan(0);
    // Unarchived elsewhere: the next board read lets the words through.
    board.archived = false;
    await waitFor(
      () =>
        expect(board.read(TARGET)?.text).toBe(
          "Typed on an archived card, more",
        ),
      { timeout: 3000 },
    );
    await waitFor(() =>
      expect(screen.queryByTestId("draft-card-archived")).toBe(null),
    );
    expect(box().value).toBe("Typed on an archived card, more");
    // Typing saves again as it did before the archive, by itself.
    unwatch();
    fireEvent.change(box(), {
      target: { value: "Typed on an archived card, more, and on" },
    });
    await waitFor(
      () =>
        expect(board.read(TARGET)?.text).toBe(
          "Typed on an archived card, more, and on",
        ),
      { timeout: 3000 },
    );
  });

  it("sent here, its board copy still on its way out: a board read never brings the sent words back", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Sent from the Mac");
    const answers = board.answers();
    const held: Array<() => void> = [];
    const d = desktop({
      ...answers,
      hylla_kanban_board: () => emptyBoard(),
      hylla_draft_clear: (args) =>
        new Promise((r) => held.push(() => r(answers.hylla_draft_clear(args)))),
    });
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() => expect(box().value).toBe("Sent from the Mac"));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(held).toHaveLength(1));
    const gets = d.calls("hylla_draft_get").length;
    // Somebody writes elsewhere on the board meanwhile, so a board read lands
    // after this count while the removal is held.
    d.wrote();
    await waitFor(
      () => expect(d.calls("hylla_draft_get").length).toBeGreaterThan(gets),
      { timeout: 3000 },
    );
    await pause(400);
    expect(box().value).toBe("");
    for (const release of held.splice(0)) release();
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    expect(box().value).toBe("");
  });

  it("a first draft sent while its save is unanswered: a board read never brings the sent words back", async () => {
    const board = new DraftBoard();
    const answers = board.answers();
    const held: Array<() => void> = [];
    const d = desktop({
      ...answers,
      hylla_kanban_board: () => emptyBoard(),
      // The board takes the save at once; its answer is held.
      hylla_draft_save: (args) => {
        const out = answers.hylla_draft_save(args);
        return new Promise((r) => held.push(() => r(out)));
      },
    });
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() =>
      expect(d.calls("hylla_draft_get").length).toBeGreaterThan(0),
    );
    fireEvent.change(box(), { target: { value: "A first thought, sent" } });
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const gets = d.calls("hylla_draft_get").length;
    // Somebody writes elsewhere on the board meanwhile, so a board read lands
    // while the save's answer is held.
    d.wrote();
    await waitFor(
      () => expect(d.calls("hylla_draft_get").length).toBeGreaterThan(gets),
      { timeout: 3000 },
    );
    await pause(400);
    expect(box().value).toBe("");
    for (const release of held.splice(0)) release();
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined(), {
      timeout: 4000,
    });
    expect(box().value).toBe("");
  }, 10_000);

  it("while a clash waits on the person, a newer save elsewhere never fills the box behind it", async () => {
    const { board } = await open("First words");
    fireEvent.change(box(), { target: { value: "First words, typed here" } });
    board.put(TARGET, "Newer words from the phone");
    await screen.findByTestId("draft-clash", {}, { timeout: 3000 });
    fireEvent.change(box(), { target: { value: "" } });
    board.put(TARGET, "Newest words from the iPad");
    const gets = board.read(TARGET)?.version;
    await pause(900);
    expect(board.read(TARGET)?.version).toBe(gets);
    expect(box().value).toBe("");
    expect(screen.getByTestId("draft-clash")).toBeTruthy();
  });

  it("a draft read that fails writes nothing and keeps the words", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Kept through a failed read");
    const answers = board.answers();
    let failing = false;
    const d = desktop({
      ...answers,
      hylla_kanban_board: () => emptyBoard(),
      hylla_draft_get: (args) => {
        if (failing) throw "the draft could not be read";
        return answers.hylla_draft_get(args);
      },
    });
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() => expect(box().value).toBe("Kept through a failed read"));
    const version = board.read(TARGET)?.version;
    failing = true;
    const gets = d.calls("hylla_draft_get").length;
    // Somebody writes elsewhere on the board, so a board read lands and the
    // box asks for its draft.
    d.wrote();
    await waitFor(
      () => expect(d.calls("hylla_draft_get").length).toBeGreaterThan(gets),
      { timeout: 3000 },
    );
    await pause(600);
    expect(d.calls("hylla_draft_save")).toEqual([]);
    expect(board.read(TARGET)?.version).toBe(version);
    expect(box().value).toBe("Kept through a failed read");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a box closed asks the board nothing more", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Open, then closed");
    const d = desktop({
      ...board.answers(),
      hylla_kanban_board: () => emptyBoard(),
    });
    const { rerender } = render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() => expect(box().value).toBe("Open, then closed"));
    rerender(<Watch client={d.client} />);
    const gets = d.calls("hylla_draft_get").length;
    const marks = d.calls("hylla_kanban_board_mark").length;
    // Another device writes on it, so a board read lands that an open box
    // would answer with a draft read.
    board.put(TARGET, "Written elsewhere once it closed");
    await waitFor(
      () =>
        expect(d.calls("hylla_kanban_board_mark").length).toBeGreaterThan(
          marks + 3,
        ),
      { timeout: 3000 },
    );
    expect(d.calls("hylla_draft_get")).toHaveLength(gets);
  });

  it("typing on an archived card tries no save of its own; board reads try again", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Before the archive");
    // No board reader here: only the box's own typing could save.
    const d = desktop(board.answers());
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Before the archive"));
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Typed on an archived card" } });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    const tries = d.calls("hylla_draft_save").length;
    fireEvent.change(box(), {
      target: { value: "Typed on an archived card, more" },
    });
    await pause(1200);
    expect(d.calls("hylla_draft_save")).toHaveLength(tries);
    expect(box().value).toBe("Typed on an archived card, more");
  });

  it("its own save heard back is no change: nothing is shown and nothing taken", async () => {
    const { board, d } = await open("Mine");
    // Counted before the save: only that write moves the mark, so the read
    // it brings may land before the save's answer is seen here.
    const gets = d.calls("hylla_draft_get").length;
    fireEvent.change(box(), { target: { value: "Mine, saved" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Mine, saved"), {
      timeout: 3000,
    });
    await waitFor(
      () => expect(d.calls("hylla_draft_get").length).toBeGreaterThan(gets),
      { timeout: 3000 },
    );
    await pause(400);
    expect(box().value).toBe("Mine, saved");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });
});
