// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanEntry, KanbanFreeCard } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from "vitest";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { THREAD_FIRST, THREAD_PIECE } from "./threadStaging";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`).
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/** The frames the card asked for, run when the test says the page painted. */
let frames: Map<number, FrameRequestCallback>;
beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
  frames = new Map();
  let next = 0;
  vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
    next += 1;
    frames.set(next, run);
    return next;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useWorkingFolder.getState().set(null);
});

/** The frame after the first paint, then the task after that frame's paint. */
async function afterPaint(): Promise<void> {
  act(() => {
    const due = [...frames.values()];
    frames.clear();
    for (const run of due) run(0);
  });
  await act(async () => {
    await new Promise((done) => setTimeout(done, 0));
  });
}

/** Paints until no piece is left to come; at most `limit` paints. */
async function drawAll(
  limit = piecesOf(LONG.length + 1).length + 1,
): Promise<void> {
  for (let paints = 0; frames.size > 0; paints += 1) {
    if (paints === limit)
      throw new Error(`still drawing after ${limit} paints`);
    await afterPaint();
  }
}

function client(): HyllaClient {
  return desktop({}).client;
}

const props = {
  person: "developer",
  recipientsDefault: ["lead"],
  onAnswered: vi.fn(),
  onClose: vi.fn(),
  onDeleted: vi.fn(),
  onArchived: vi.fn(),
  onMoved: vi.fn(),
};

function comments(n: number, prefix = "c"): KanbanEntry[] {
  return Array.from({ length: n }, (_, i) => ({
    id: `${prefix}-${i}`,
    author: "builder",
    body: `Words ${prefix} ${i}.`,
  }));
}

function boardCard(
  thread: KanbanEntry[],
  id = "hylla.work@main/card/long",
): KanbanFreeCard {
  return {
    id,
    title: "A long thread",
    column: "running",
    branch: null,
    body: "The card's own words.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: thread,
    questions: [],
    outcomes: [],
  };
}

/** The comment rows drawn now, by id, in document order. */
function rows(): string[] {
  return [
    ...screen
      .getByTestId("kanban-thread")
      .querySelectorAll<HTMLElement>("li[data-entry-id]"),
  ].map((li) => li.dataset.entryId ?? "");
}

const ids = (thread: KanbanEntry[]) => thread.map((c) => c.id);

/** Records every element brought into view, by entry id or test id. */
function watchScrolls(onShow?: (el: Element) => void): string[] {
  const seen: string[] = [];
  Element.prototype.scrollIntoView = function (this: Element) {
    seen.push(
      this.getAttribute("data-entry-id") ??
        this.getAttribute("data-testid") ??
        this.tagName,
    );
    onShow?.(this);
  };
  onTestFinished(() => {
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });
  return seen;
}

/**
 * Lays the card's body out as a browser would: 50px a comment row, 100px
 * of other content, 400px of room. Writes to its scroll are clamped and fire
 * no event, as a browser's fire theirs only later.
 */
function layOut(body: HTMLElement, top = 0): { top: () => number } {
  let at = top;
  const thread = screen.getByTestId("kanban-thread");
  const total = () => 100 + thread.childElementCount * 50;
  const clamp = (value: number) => Math.max(0, Math.min(value, total() - 400));
  Object.defineProperties(body, {
    clientHeight: { configurable: true, value: 400 },
    scrollHeight: { configurable: true, get: total },
    scrollTop: {
      configurable: true,
      get: () => (at = clamp(at)),
      set: (value: number) => {
        at = clamp(value);
      },
    },
  });
  return { top: () => body.scrollTop };
}

const LONG = comments(200);

/** The pieces a thread of `n` comes in after its first draw, in order. */
function piecesOf(n: number): number[] {
  const pieces: number[] = [];
  for (let left = n - THREAD_FIRST; left > 0; left -= THREAD_PIECE)
    pieces.push(Math.min(THREAD_PIECE, left));
  return pieces;
}

/** The rows drawn after each piece of a thread of `n` comes in. */
function drawnAfterEach(n: number): number[] {
  let drawn = THREAD_FIRST;
  return piecesOf(n).map((piece) => {
    drawn += piece;
    return drawn;
  });
}

/** The body's scroll at the end of the first draw, as `layOut` lays it. */
const FIRST_END = 100 + THREAD_FIRST * 50 - 400;

describe("a long thread draws the rows near the screen first", () => {
  it("opens with only its last THREAD_FIRST comments, in order, and the true count", () => {
    const seen = watchScrolls();
    render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    expect(rows()).toEqual(ids(LONG.slice(-THREAD_FIRST)));
    expect(screen.getByText("Comments (200)")).toBeTruthy();
    expect(seen).toContain("c-199");
  });

  it("draws the rest after the paint, above, one piece a frame, newest first", async () => {
    render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    // The frame alone adds nothing: each piece waits for that frame's paint.
    act(() => {
      const due = [...frames.values()];
      frames.clear();
      for (const run of due) run(0);
    });
    expect(rows()).toEqual(ids(LONG.slice(-THREAD_FIRST)));
    await act(async () => {
      await new Promise((done) => setTimeout(done, 0));
    });
    expect(rows()).toEqual(ids(LONG.slice(-(THREAD_FIRST + THREAD_PIECE))));
    // The next piece asks for the next frame.
    expect(frames.size).toBe(1);
    const drawn = [THREAD_FIRST + THREAD_PIECE];
    while (frames.size > 0) {
      await afterPaint();
      const now = rows();
      expect(now).toEqual(ids(LONG.slice(-now.length)));
      drawn.push(now.length);
    }
    expect(drawn).toEqual(drawnAfterEach(LONG.length));
    expect(rows()).toEqual(ids(LONG));
    expect(screen.getByText("Comments (200)")).toBeTruthy();
  });

  it("keeps the view still as each piece is added, and takes it as the card's own scroll", async () => {
    // Shown from the end: the reveal scrolls there, as a browser does.
    const seen = watchScrolls((el) => {
      const body = el.closest<HTMLElement>('[data-testid="kanban-card-body"]');
      if (body === null) return;
      body.scrollTop = body.scrollHeight - body.clientHeight;
      fireEvent.scroll(body);
    });
    // Kept from a recent close: drawn before its read lands.
    const view = render(
      <KanbanCardDetail
        card={boardCard(LONG)}
        threadLoaded={false}
        client={client()}
        {...props}
      />,
    );
    const body = screen.getByTestId("kanban-card-body");
    // A little above the end of what is drawn.
    const place = layOut(body, FIRST_END - 100);
    expect(body.scrollHeight).toBe(100 + THREAD_FIRST * 50);
    // Each piece grows the body by its rows of 50px, and the body scrolls by
    // as much: the rows seen before are seen still.
    let top = FIRST_END - 100;
    for (const added of piecesOf(LONG.length)) {
      await afterPaint();
      top += added * 50;
      expect(place.top()).toBe(top);
    }
    expect(rows()).toHaveLength(200);
    expect(frames.size).toBe(0);
    // The browser tells of the scroll only later.
    fireEvent.scroll(body);
    expect(seen).toEqual([]);
    // Had the scroll been taken for the reader's, the card would not now
    // bring its last comment into view.
    view.rerender(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    expect(seen).toEqual(["c-199"]);
  });

  it("judges an arrival by where the reader is after the rest is added", async () => {
    const seen = watchScrolls();
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    // At the end of what is drawn.
    layOut(body, FIRST_END);
    await drawAll();
    expect(body.scrollTop).toBe(FIRST_END + (LONG.length - THREAD_FIRST) * 50);
    seen.length = 0;
    const arrived = { id: "c-new", author: "planner", body: "Just now." };
    view.rerender(
      <KanbanCardDetail
        card={boardCard([...LONG, arrived])}
        client={client()}
        {...props}
      />,
    );
    expect(seen).toEqual(["c-new"]);
  });

  it("does not move a reader who is above the thread when the rest comes", async () => {
    render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    const place = layOut(body, 0);
    // The first row drawn is below the top of the room: the reader sees
    // what is above the thread.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
      function (this: HTMLElement) {
        const top = this.dataset.entryId === undefined ? 0 : 300;
        return DOMRect.fromRect({ x: 0, y: top, width: 0, height: 0 });
      },
    );
    for (const _ of piecesOf(LONG.length)) {
      await afterPaint();
      expect(place.top()).toBe(0);
    }
    expect(rows()).toHaveLength(200);
  });

  it("brings the next piece on the next frame to a reader at the top of what is drawn", async () => {
    render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    const place = layOut(body, FIRST_END);
    await afterPaint();
    expect(rows()).toHaveLength(THREAD_FIRST + THREAD_PIECE);
    // Scrolled up to the first row drawn, past the 100px above the thread.
    body.scrollTop = 100;
    fireEvent.scroll(body);
    await afterPaint();
    expect(rows()).toEqual(ids(LONG.slice(-(THREAD_FIRST + 2 * THREAD_PIECE))));
    // The rows the reader saw stay in sight, the new piece above them.
    expect(place.top()).toBe(100 + THREAD_PIECE * 50);
  });

  it("unmounted mid-way, asks for no more frames and draws nothing late", async () => {
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    await afterPaint();
    expect(rows()).toHaveLength(THREAD_FIRST + THREAD_PIECE);
    expect(frames.size).toBe(1);
    view.unmount();
    expect(frames.size).toBe(0);
  });

  it("switched to another card mid-way, stops this card's pieces and stages the other's", async () => {
    const other = comments(200, "b");
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    await afterPaint();
    expect(rows()).toEqual(ids(LONG.slice(-(THREAD_FIRST + THREAD_PIECE))));
    view.rerender(
      <KanbanCardDetail
        card={boardCard(other, "hylla.work@main/card/other")}
        client={client()}
        {...props}
      />,
    );
    expect(rows()).toEqual(ids(other.slice(-THREAD_FIRST)));
    expect(frames.size).toBe(1);
    await afterPaint();
    expect(rows()).toEqual(ids(other.slice(-(THREAD_FIRST + THREAD_PIECE))));
    await drawAll();
    expect(rows()).toEqual(ids(other));
  });

  it("shows and follows a comment that arrives while the pieces still come", async () => {
    const seen = watchScrolls();
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    // At the end of what is drawn.
    layOut(body, FIRST_END);
    await afterPaint();
    expect(body.scrollTop).toBe(FIRST_END + THREAD_PIECE * 50);
    seen.length = 0;
    const arrived = { id: "c-new", author: "planner", body: "Just now." };
    const grown = [...LONG, arrived];
    view.rerender(
      <KanbanCardDetail card={boardCard(grown)} client={client()} {...props} />,
    );
    expect(rows()).toEqual(
      ids(grown.slice(-(THREAD_FIRST + THREAD_PIECE + 1))),
    );
    expect(seen).toEqual(["c-new"]);
    await drawAll();
    expect(rows()).toEqual(ids(grown));
  });

  it("draws the whole thread at once when a link names a comment not drawn yet", async () => {
    const seen = watchScrolls();
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    await afterPaint();
    expect(rows()).toHaveLength(THREAD_FIRST + THREAD_PIECE);
    view.rerender(
      <KanbanCardDetail
        card={boardCard(LONG)}
        focusQuestionId="c-5"
        client={client()}
        {...props}
      />,
    );
    expect(rows()).toEqual(ids(LONG));
    expect(frames.size).toBe(0);
    const linked = document.querySelector('li[data-entry-id="c-5"]');
    expect(document.activeElement).toBe(linked);
    expect(seen).toContain("c-5");
  });

  it("draws a thread of THREAD_FIRST at once and stages nothing", async () => {
    const short = comments(THREAD_FIRST);
    render(
      <KanbanCardDetail card={boardCard(short)} client={client()} {...props} />,
    );
    expect(rows()).toEqual(ids(short));
    expect(frames.size).toBe(0);
    await afterPaint();
    expect(rows()).toEqual(ids(short));
  });

  it("draws the whole thread at once when opened on a linked earlier comment", () => {
    const seen = watchScrolls();
    render(
      <KanbanCardDetail
        card={boardCard(LONG)}
        focusQuestionId="c-50"
        client={client()}
        {...props}
      />,
    );
    expect(rows()).toEqual(ids(LONG));
    const linked = document.querySelector('li[data-entry-id="c-50"]');
    expect(document.activeElement).toBe(linked);
    expect(seen).toContain("c-50");
  });

  it("closed before the paint, draws nothing late, and stages again on a new open", async () => {
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    view.rerender(
      <KanbanCardDetail card={null} client={client()} {...props} />,
    );
    await afterPaint();
    expect(screen.queryByTestId("kanban-thread")).toBeNull();
    view.rerender(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    expect(rows()).toEqual(ids(LONG.slice(-THREAD_FIRST)));
    await drawAll();
    expect(rows()).toEqual(ids(LONG));
  });

  it("switched to another long card, shows only that card's rows and stages it afresh", async () => {
    const other = comments(200, "b");
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    view.rerender(
      <KanbanCardDetail
        card={boardCard(other, "hylla.work@main/card/other")}
        client={client()}
        {...props}
      />,
    );
    expect(rows()).toEqual(ids(other.slice(-THREAD_FIRST)));
    await drawAll();
    expect(rows()).toEqual(ids(other));
    // Whole on this card says nothing of the next.
    view.rerender(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    expect(rows()).toEqual(ids(LONG.slice(-THREAD_FIRST)));
  });

  it("shows a comment that arrives before the paint as the last row", async () => {
    const view = render(
      <KanbanCardDetail card={boardCard(LONG)} client={client()} {...props} />,
    );
    const arrived = { id: "c-new", author: "planner", body: "Just now." };
    const grown = [...LONG, arrived];
    view.rerender(
      <KanbanCardDetail card={boardCard(grown)} client={client()} {...props} />,
    );
    expect(rows()).toEqual(ids(grown.slice(-(THREAD_FIRST + 1))));
    expect(screen.getByText("Comments (201)")).toBeTruthy();
    await drawAll();
    expect(rows()).toEqual(ids(grown));
  });
});
