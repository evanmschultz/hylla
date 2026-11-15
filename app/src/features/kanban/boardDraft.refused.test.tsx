// @vitest-environment jsdom

import { onBoardRead } from "@/lib/boardReader";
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
import { type ReactElement, useEffect, useState } from "react";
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
 * A draft the board refuses keeps its words here, says the board's own
 * sentence, and is tried again only when the person changes the box or
 * opens it again: the same save is refused the same way.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  clearMocks();
});

const TARGET: DraftTarget = { card_id: "hylla.work@main/card/refused" };
const KEY = "refused-box";
const WORDS = "Words the board will not keep";
const MESSAGE =
  "A link in this draft could not be kept, so it was not saved. Your text is kept here.";
const LINK: LinkRequest = {
  key: "plan",
  target: { kind: "card", id: "hylla.work@main/card/plan" },
};

function Box({ client }: { client: HyllaClient }): ReactElement {
  const [text, setText] = useFieldDraft(KEY);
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
      <button type="button" onClick={() => setTo(["ann"])}>
        For Ann
      </button>
      <button type="button" onClick={() => setLinks([LINK])}>
        Pick a link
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

/** A run card's recipients, worked out from the board read `_reads`. */
function recipientsAt(_reads: number): string[] {
  return ["orch"];
}

/**
 * The box as a card's page holds it: rendered again on each board read, with
 * its recipients worked out afresh each time, so the same names come as a
 * new list.
 */
function CardBox({ client }: { client: HyllaClient }): ReactElement {
  useKanbanBoard(client, 150);
  const [reads, setReads] = useState(0);
  useEffect(() => onBoardRead(() => setReads((n) => n + 1)), []);
  const to = recipientsAt(reads);
  const [text, setText] = useFieldDraft(KEY);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const draft = useBoardDraft({
    client,
    target: TARGET,
    key: KEY,
    text,
    setText,
    to,
    setTo: () => {},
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
      <DraftConflict draft={draft} />
    </div>
  );
}

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
const typed = () => box().value;
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));
const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

function setUp(message = MESSAGE, kind = "bad_link") {
  const board = new DraftBoard();
  board.refused = { kind, message };
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  const saves = () => d.calls("hylla_draft_save");
  return { board, d, saves };
}

/** The board's sentence, shown as it is, with no clash beside it. */
async function refusedShown(message = MESSAGE): Promise<void> {
  const notice = await screen.findByTestId(
    "draft-refused",
    {},
    { timeout: 3000 },
  );
  expect(notice.textContent).toBe(message);
  expect(notice.getAttribute("role")).toBe("status");
  expect(screen.queryByTestId("draft-clash")).toBe(null);
  expect(screen.queryByTestId("draft-unsaved")).toBe(null);
}

/** Opens the box and types `WORDS`, which the board refuses. */
async function typeRefused(
  s: ReturnType<typeof setUp>,
  message = MESSAGE,
): Promise<void> {
  await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
  fireEvent.change(box(), { target: { value: WORDS } });
  await refusedShown(message);
  expect(s.saves()).toHaveLength(1);
}

describe("a draft the board refuses", () => {
  it("keeps its words here and on the device, says the board's sentence, and is never tried again by itself", async () => {
    const s = setUp();
    render(<Box client={s.d.client} />);
    await typeRefused(s);
    expect(typed()).toBe(WORDS);
    expect(readFieldDraft(KEY)).toBe(WORDS);
    vi.useFakeTimers();
    await later(30_000);
    expect(s.saves()).toHaveLength(1);
    expect(screen.getByTestId("draft-refused").textContent).toBe(MESSAGE);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(typed()).toBe(WORDS);
    expect(s.board.read(TARGET)).toBeUndefined();
  });

  it("is tried once when the text changes, and its notice ends once the board takes it", async () => {
    const s = setUp();
    render(<Box client={s.d.client} />);
    await typeRefused(s);
    vi.useFakeTimers();
    fireEvent.change(box(), { target: { value: `${WORDS}, and more` } });
    await later(599);
    expect(s.saves()).toHaveLength(1);
    await later(1);
    expect(s.saves()).toHaveLength(2);
    // Still refused: the notice stays, and nothing loops.
    await later(30_000);
    expect(s.saves()).toHaveLength(2);
    expect(screen.getByTestId("draft-refused").textContent).toBe(MESSAGE);
    s.board.refused = null;
    fireEvent.change(box(), { target: { value: `${WORDS}, and fixed` } });
    await later(600);
    expect(s.saves()).toHaveLength(3);
    expect(s.board.read(TARGET)?.text).toBe(`${WORDS}, and fixed`);
    expect(screen.queryByTestId("draft-refused")).toBe(null);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(unsavedBoardDrafts()).toEqual([]);
  });

  it("is tried once when the person changes who it is for, and once when a link is added", async () => {
    const s = setUp();
    render(<Box client={s.d.client} />);
    await typeRefused(s);
    vi.useFakeTimers();
    fireEvent.click(screen.getByRole("button", { name: "For Ann" }));
    await later(600);
    expect(s.saves()).toHaveLength(2);
    expect((s.saves()[1]?.request as { to: string[] }).to).toEqual(["ann"]);
    fireEvent.click(screen.getByRole("button", { name: "Pick a link" }));
    await later(600);
    expect(s.saves()).toHaveLength(3);
    expect((s.saves()[2]?.request as { links: LinkRequest[] }).links).toEqual([
      LINK,
    ]);
    await later(30_000);
    expect(s.saves()).toHaveLength(3);
    expect(screen.getByTestId("draft-refused").textContent).toBe(MESSAGE);
    expect(typed()).toBe(WORDS);
  });

  it("opened again, is tried once on opening, and says the refusal again with the words intact", async () => {
    const s = setUp();
    const first = render(<Box client={s.d.client} />);
    await typeRefused(s);
    first.unmount();
    render(<Box client={s.d.client} />);
    await waitFor(() => expect(s.saves()).toHaveLength(2));
    await refusedShown();
    expect(typed()).toBe(WORDS);
    expect(readFieldDraft(KEY)).toBe(WORDS);
    await pause(800);
    expect(s.saves()).toHaveLength(2);
  });

  it("is not tried again on a board read", async () => {
    const s = setUp();
    render(
      <>
        <Watch client={s.d.client} />
        <Box client={s.d.client} />
      </>,
    );
    await typeRefused(s);
    const reads = s.d.calls("hylla_draft_get").length;
    // Another writer moved the board: the box's reader hears it and asks.
    s.d.wrote();
    await waitFor(() =>
      expect(s.d.calls("hylla_draft_get").length).toBeGreaterThan(reads),
    );
    await pause(800);
    expect(s.saves()).toHaveLength(1);
    expect(screen.getByTestId("draft-refused").textContent).toBe(MESSAGE);
    expect(typed()).toBe(WORDS);
  });

  it("is not tried again when a board read renders the box with the same words", async () => {
    const s = setUp();
    render(<CardBox client={s.d.client} />);
    await typeRefused(s);
    for (let i = 0; i < 3; i++) {
      const reads = s.d.calls("hylla_draft_get").length;
      s.d.wrote();
      await waitFor(() =>
        expect(s.d.calls("hylla_draft_get").length).toBeGreaterThan(reads),
      );
      await pause(800);
    }
    expect(s.saves()).toHaveLength(1);
    expect(screen.getByTestId("draft-refused").textContent).toBe(MESSAGE);
    expect(typed()).toBe(WORDS);
  });

  it("is named to a quit with the board's sentence as the reason", async () => {
    const s = setUp();
    render(<Box client={s.d.client} />);
    await typeRefused(s);
    expect(unsavedBoardDrafts()).toEqual([
      { id: `${TARGET.card_id}|`, what: "A draft", why: MESSAGE },
    ]);
  });

  it("ends its notice once the box is emptied", async () => {
    const s = setUp();
    render(<Box client={s.d.client} />);
    await typeRefused(s);
    fireEvent.change(box(), { target: { value: "" } });
    await waitFor(() =>
      expect(screen.queryByTestId("draft-refused")).toBe(null),
    );
    expect(unsavedBoardDrafts()).toEqual([]);
  });

  it("of a kind this page does not know, is handled as any refusal", async () => {
    const newer = "This draft cannot be kept for a reason Hylla added later.";
    const s = setUp(newer, "kind_from_a_newer_desktop");
    render(<Box client={s.d.client} />);
    await typeRefused(s, newer);
    expect(typed()).toBe(WORDS);
    vi.useFakeTimers();
    await later(30_000);
    expect(s.saves()).toHaveLength(1);
    expect(unsavedBoardDrafts()[0]?.why).toBe(newer);
  });
});

// The board hands out no base that is not a version, so one it calls bad is
// damaged on this device: the words go again as a first draft.
describe("a save the board refuses for its base", () => {
  it("drops the base and saves again as a first draft, with no refusal said", async () => {
    const board = new DraftBoard();
    const answers = board.answers();
    let damaged = false;
    const d = desktop({
      ...answers,
      hylla_kanban_board: () => emptyBoard(),
      hylla_draft_save: (r: unknown) => {
        const base =
          (r as { request: { base?: string | null } }).request.base ?? null;
        if (damaged && base !== null) {
          return { outcome: "refused", kind: "bad_version", message: MESSAGE };
        }
        return answers.hylla_draft_save(r as never);
      },
    });
    const saves = () => d.calls("hylla_draft_save");
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: WORDS } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe(WORDS));
    // The base this device holds is refused as no version; no draft is open.
    damaged = true;
    board.deleteDraft(TARGET);
    fireEvent.change(box(), { target: { value: `${WORDS}, and more` } });
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe(`${WORDS}, and more`),
      { timeout: 3000 },
    );
    const bases = saves().map(
      (c) => (c.request as { base?: string | null }).base ?? null,
    );
    expect(bases.slice(-2)).toEqual([expect.any(String), null]);
    expect(screen.queryByTestId("draft-refused")).toBe(null);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(typed()).toBe(`${WORDS}, and more`);
  });
});

// A save answered late: newer words were typed while it waited, so their
// own save is owed whatever the board says of the older one.
describe("a refusal answered after newer words were typed", () => {
  const NEWER = `${WORDS}, corrected`;
  const NEWER_MESSAGE = "The corrected draft could not be kept either.";

  function setUpHeld() {
    const board = new DraftBoard();
    const answers = board.answers();
    let holding = false;
    let answer: (v: unknown) => void = () => {};
    const d = desktop({
      ...answers,
      hylla_kanban_board: () => emptyBoard(),
      hylla_draft_save: (r: unknown) => {
        if (!holding) return answers.hylla_draft_save(r as never);
        holding = false;
        return new Promise((resolve) => {
          answer = resolve;
        });
      },
    });
    const saves = () => d.calls("hylla_draft_save");
    const sent = (i: number) =>
      saves()[i]?.request as { text: string; base?: string | null };
    const holdNext = () => {
      holding = true;
    };
    const answerHeld = async (v: unknown) => {
      await act(async () => answer(v));
      await later(0);
    };
    return { board, d, saves, sent, holdNext, answerHeld };
  }

  /** Types `WORDS`, whose save is held, then `NEWER` past its debounce. */
  async function typeOverHeld(s: ReturnType<typeof setUpHeld>) {
    await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
    vi.useFakeTimers();
    s.holdNext();
    fireEvent.change(box(), { target: { value: WORDS } });
    await later(600);
    expect(s.saves()).toHaveLength(1);
    fireEvent.change(box(), { target: { value: NEWER } });
    await later(600);
    expect(s.saves()).toHaveLength(1);
  }

  const refusal = { outcome: "refused", kind: "bad_link", message: MESSAGE };

  it("sends the newer words once, and says nothing once the board takes them", async () => {
    const s = setUpHeld();
    render(<Box client={s.d.client} />);
    await typeOverHeld(s);
    await s.answerHeld(refusal);
    await later(600);
    expect(s.saves()).toHaveLength(2);
    expect(s.sent(1).text).toBe(NEWER);
    expect(s.board.read(TARGET)?.text).toBe(NEWER);
    expect(screen.queryByTestId("draft-refused")).toBe(null);
    expect(screen.queryByTestId("draft-unsaved")).toBe(null);
    await later(30_000);
    expect(s.saves()).toHaveLength(2);
    expect(typed()).toBe(NEWER);
  });

  it("says the newer words' own refusal when the board refuses them too", async () => {
    const s = setUpHeld();
    render(<Box client={s.d.client} />);
    await typeOverHeld(s);
    s.board.refused = { kind: "bad_link", message: NEWER_MESSAGE };
    await s.answerHeld(refusal);
    await later(600);
    expect(s.saves()).toHaveLength(2);
    expect(s.sent(1).text).toBe(NEWER);
    expect(screen.getByTestId("draft-refused").textContent).toBe(NEWER_MESSAGE);
    expect(screen.queryByTestId("draft-unsaved")).toBe(null);
    await later(30_000);
    expect(s.saves()).toHaveLength(2);
    expect(typed()).toBe(NEWER);
  });

  /** Saves `first` so the device holds a base, then holds the next save. */
  async function savedThenHeld(s: ReturnType<typeof setUpHeld>) {
    await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
    vi.useFakeTimers();
    fireEvent.change(box(), { target: { value: "first" } });
    await later(600);
    expect(s.board.read(TARGET)?.text).toBe("first");
    s.holdNext();
    fireEvent.change(box(), { target: { value: WORDS } });
    await later(600);
    expect(s.saves()).toHaveLength(2);
    expect(s.sent(1).base).toEqual(expect.any(String));
  }

  const badBase = { outcome: "refused", kind: "bad_version", message: MESSAGE };

  it("refused for its base with nothing newer owed, goes again once as a first draft", async () => {
    const s = setUpHeld();
    render(<Box client={s.d.client} />);
    await savedThenHeld(s);
    await s.answerHeld(badBase);
    await later(600);
    expect(s.saves()).toHaveLength(3);
    expect(s.sent(2).text).toBe(WORDS);
    expect(s.sent(2).base).toBeUndefined();
    await later(30_000);
    expect(s.saves()).toHaveLength(3);
    expect(screen.queryByTestId("draft-refused")).toBe(null);
  });

  it("refused for its base with newer words owed, sends them once as a first draft", async () => {
    const s = setUpHeld();
    render(<Box client={s.d.client} />);
    await savedThenHeld(s);
    fireEvent.change(box(), { target: { value: NEWER } });
    await later(600);
    expect(s.saves()).toHaveLength(2);
    await s.answerHeld(badBase);
    await later(600);
    expect(s.saves()).toHaveLength(3);
    expect(s.sent(2).text).toBe(NEWER);
    expect(s.sent(2).base).toBeUndefined();
    await later(30_000);
    expect(s.saves()).toHaveLength(3);
    expect(screen.queryByTestId("draft-refused")).toBe(null);
  });
});

describe("a save that cannot reach the board", () => {
  it("is still tried again every 3 s, with no refusal said", async () => {
    const s = setUp();
    s.board.refused = null;
    render(<Box client={s.d.client} />);
    await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
    s.board.away = true;
    vi.useFakeTimers();
    fireEvent.change(box(), { target: { value: WORDS } });
    await later(600);
    expect(screen.getByTestId("draft-unsaved")).not.toBe(null);
    const tried = s.saves().length;
    expect(tried).toBe(1);
    await later(3000);
    expect(s.saves()).toHaveLength(tried + 1);
    await later(3000);
    expect(s.saves()).toHaveLength(tried + 2);
    expect(screen.queryByTestId("draft-refused")).toBe(null);
    expect(typed()).toBe(WORDS);
  });
});
