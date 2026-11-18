// @vitest-environment jsdom

import { readFieldDraft, useFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { DraftTarget, HyllaClient, LinkRequest } from "@/lib/hylla";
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
import { unsavedBoardDrafts, useBoardDraft } from "./boardDraft";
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

/**
 * Words in a box are never replaced by nothing unasked: where the board says
 * the draft is gone or blank, the words stay, here and in this device's own
 * copy, and the person chooses.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
});

const TARGET: DraftTarget = { card_id: "hylla.work@main/card/keeps" };
const KEY = "keeps-box";
const WORDS = "Thirty-five minutes of an answer";
const REMOVED =
  "This draft was sent or removed on another device. Your text is still in this box.";
const LINK: LinkRequest = {
  key: "plan",
  target: { kind: "card", id: "hylla.work@main/card/plan" },
};

function Box({ client }: { client: HyllaClient }): ReactElement {
  const [text, setText, textSent] = useFieldDraft(KEY);
  const [to, setTo] = useState<string[]>([]);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const draft = useBoardDraft({
    client,
    target: TARGET,
    key: KEY,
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
      <button type="button" onClick={() => setLinks([LINK])}>
        Pick a link
      </button>
      <output data-testid="links">{links.map((l) => l.key).join(" ")}</output>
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
const typed = () => box().value;
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

function setUp() {
  const board = new DraftBoard();
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  return { board, d };
}

/** Types `WORDS` and waits until the board holds them as this box's draft. */
async function typeAndSave(board: DraftBoard): Promise<void> {
  fireEvent.change(box(), { target: { value: WORDS } });
  await waitFor(() => expect(board.read(TARGET)?.text).toBe(WORDS));
  const saved = board.read(TARGET)?.version;
  await waitFor(() =>
    expect(
      JSON.parse(localStorage.getItem(`hylla:board-draft:${KEY}`) ?? "null")
        ?.base,
    ).toBe(saved),
  );
}

/** The words are on screen and in this device's copy, and the clash says so. */
async function kept(notice: string): Promise<void> {
  // Waits for the board's answer to land either way: shown, or wiped.
  await waitFor(
    () =>
      expect(
        screen.queryByTestId("draft-clash") !== null || typed() !== WORDS,
      ).toBe(true),
    { timeout: 3000 },
  );
  expect(typed()).toBe(WORDS);
  expect(readFieldDraft(KEY)).toBe(WORDS);
  expect(screen.getByTestId("draft-clash").textContent).toContain(notice);
}

const lastSaveBase = (d: ReturnType<typeof setUp>["d"]) => {
  const saves = d.calls("hylla_draft_save");
  const last = saves[saves.length - 1]?.request as
    | { base?: string | null }
    | undefined;
  return last?.base ?? null;
};

describe("words in a box are never replaced by nothing unasked", () => {
  it("opened over a draft the board no longer holds: the words stay, every time it opens, until the person chooses", async () => {
    const { board, d } = setUp();
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    first.unmount();
    board.deleteDraft(TARGET);
    const second = render(<Box client={d.client} />);
    await kept(REMOVED);
    // A quit says the board does not hold them.
    expect(unsavedBoardDrafts()).toHaveLength(1);
    await pause(800);
    expect(typed()).toBe(WORDS);
    expect(board.read(TARGET)).toBeUndefined();
    second.unmount();
    render(<Box client={d.client} />);
    await kept(REMOVED);
  });

  it("opened over a blank draft another device saved: the words stay, beside it", async () => {
    const { board, d } = setUp();
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    first.unmount();
    const blank = board.put(TARGET, "");
    render(<Box client={d.client} />);
    await kept("This draft has two versions.");
    // Kept, the words go back over the blank version.
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    await waitFor(() => expect(board.read(TARGET)?.text).toBe(WORDS));
    expect(lastSaveBase(d)).toBe(blank.version);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a save refused as stale, the draft gone and nothing typed since: the words stay", async () => {
    const { board, d } = setUp();
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    // Sent on the phone. Saved and removed between two polls, the drafts
    // read the same as before, so the write is said as the desktop says it.
    board.deleteDraft(TARGET);
    d.wrote();
    await kept(REMOVED);
    await pause(800);
    expect(typed()).toBe(WORDS);
    expect(readFieldDraft(KEY)).toBe(WORDS);
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("on a card archived as its draft went: the words stay and the clash asks first; kept, the archive is said", async () => {
    const { board, d } = setUp();
    render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    board.deleteDraft(TARGET);
    board.archived = true;
    d.wrote();
    await kept(REMOVED);
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
    fireEvent.click(screen.getByRole("button", { name: "Keep it as a draft" }));
    const archived = await screen.findByTestId("draft-card-archived");
    expect(archived.textContent).toBe(
      "This card is archived. Unarchive it to keep writing.",
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(typed()).toBe(WORDS);
    expect(readFieldDraft(KEY)).toBe(WORDS);
  });

  it("clears the words here and in this device's copy only when the person says so", async () => {
    const { board, d } = setUp();
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    first.unmount();
    board.deleteDraft(TARGET);
    render(<Box client={d.client} />);
    await kept(REMOVED);
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    // Cleared once the words are set aside on this device.
    await waitFor(() => expect(typed()).toBe(""));
    expect(readFieldDraft(KEY)).toBe("");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    await pause(800);
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("saves the words as the draft again when the person keeps them, as a first draft", async () => {
    const { board, d } = setUp();
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    first.unmount();
    board.deleteDraft(TARGET);
    render(<Box client={d.client} />);
    await kept(REMOVED);
    const saves = d.calls("hylla_draft_save").length;
    fireEvent.click(screen.getByRole("button", { name: "Keep it as a draft" }));
    await waitFor(() => expect(board.read(TARGET)?.text).toBe(WORDS));
    expect(d.calls("hylla_draft_save")).toHaveLength(saves + 1);
    expect(lastSaveBase(d)).toBe(null);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(typed()).toBe(WORDS);
  });
});

describe("a box that holds only links is never replaced by nothing unasked", () => {
  const shownLinks = () => screen.getByTestId("links").textContent;

  /** A box holding one link and no words, saved as the board's draft. */
  async function linksSaved(): Promise<ReturnType<typeof setUp>> {
    const s = setUp();
    render(
      <>
        <Watch client={s.d.client} />
        <Box client={s.d.client} />
      </>,
    );
    await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Pick a link" }));
    await waitFor(() => expect(s.board.read(TARGET)?.links).toEqual([LINK]));
    const saved = s.board.read(TARGET)?.version;
    await waitFor(() =>
      expect(
        JSON.parse(localStorage.getItem(`hylla:board-draft:${KEY}`) ?? "null")
          ?.base,
      ).toBe(saved),
    );
    return s;
  }

  it("sent on another device: the link stays and the clash asks", async () => {
    const { board, d } = await linksSaved();
    board.deleteDraft(TARGET);
    d.wrote();
    const clash = await screen.findByTestId(
      "draft-clash",
      {},
      { timeout: 3000 },
    );
    expect(clash.textContent).toContain(REMOVED);
    await pause(800);
    expect(shownLinks()).toBe("plan");
  });

  it("saved blank on another device: the link stays and the clash asks", async () => {
    const { board, d } = await linksSaved();
    board.put(TARGET, "");
    d.wrote();
    await screen.findByTestId("draft-clash", {}, { timeout: 3000 });
    await pause(800);
    expect(shownLinks()).toBe("plan");
  });

  it("cleared only when the person says so", async () => {
    const { board, d } = await linksSaved();
    board.deleteDraft(TARGET);
    d.wrote();
    await screen.findByTestId("draft-clash", {}, { timeout: 3000 });
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    await waitFor(() => expect(shownLinks()).toBe(""));
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });
});

describe("what still follows the board as before", () => {
  it("an empty box takes the board's text", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "Started on the phone");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Started on the phone"));
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("a box holding only what it last saved takes newer words from another device", async () => {
    const { board, d } = setUp();
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    first.unmount();
    board.put(TARGET, "Newer words from the phone");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Newer words from the phone"));
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("after this device sends, the box is empty and stays empty, with no notice", async () => {
    const { board, d } = setUp();
    const first = render(
      <>
        <Watch client={d.client} />
        <Box client={d.client} />
      </>,
    );
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    await typeAndSave(board);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    await pause(800);
    expect(typed()).toBe("");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    first.unmount();
    render(<Box client={d.client} />);
    await pause(800);
    expect(typed()).toBe("");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });
});
