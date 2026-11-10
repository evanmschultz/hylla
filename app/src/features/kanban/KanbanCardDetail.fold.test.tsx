// @vitest-environment jsdom

import { NO_PROJECT } from "@/features/attachments/AddFiles";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { AttachmentPlace, HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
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
import { LINK_NOTE } from "./Attachments";
import { pickCardAction } from "./cardActions.test-support";
import { type Answer, desktop, type TestDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock (`desktop.test-support.ts`). Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * Every native disclosure drawn on a card while a test runs, error boxes
 * included: one is a second fold control beside the shared arrow (DL-546
 * item 1), in whatever state of the card it shows up.
 */
let disclosures: string[] = [];
let watching: MutationObserver | null = null;

function noteDisclosures(node: Node): void {
  if (!(node instanceof Element)) return;
  const found = [
    ...(node.matches("details, summary") ? [node] : []),
    ...node.querySelectorAll("details, summary"),
  ];
  for (const el of found)
    disclosures.push(`${el.tagName.toLowerCase()}: ${el.textContent}`);
}

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
  disclosures = [];
  watching = new MutationObserver((records) => {
    for (const r of records) for (const n of r.addedNodes) noteDisclosures(n);
  });
  watching.observe(document.body, { childList: true, subtree: true });
});
afterEach(() => {
  for (const r of watching?.takeRecords() ?? [])
    for (const n of r.addedNodes) noteDisclosures(n);
  watching?.disconnect();
  watching = null;
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useWorkingFolder.getState().set(null);
  expect(disclosures, "a native disclosure on the card").toEqual([]);
});

const CARD = "hylla.work@main/card/fold";
const Q = "hylla.work@main/question/which";

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Fold everything",
    column: "waiting_on_human",
    branch: null,
    body: "The card's own words.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [
      { id: "c-plain", author: "builder", body: "Plain words only." },
      { id: "c-marked", author: "reviewer", body: "Some **bold** words." },
    ],
    questions: [],
    outcomes: [],
    // A reply starts with the card's own recipients.
    to: ["lead"],
    ...over,
  };
}

const PLACE: AttachmentPlace = {
  project: "/work/hylla",
  in_repo: true,
  folder: "/work/hylla/.hylla/attachments",
  chosen: false,
  choose_in: "/work/hylla/.hylla/attachments",
};

/**
 * The desktop: files go to PLACE, and a comment is saved; `over` answers a
 * command differently.
 */
function desk(over: Record<string, Answer> = {}): TestDesktop {
  return desktop({
    hylla_attachment_place: () => PLACE,
    hylla_card_comment: () => ({
      node_id: "c-new",
      card_id: CARD,
      attached: 0,
    }),
    ...over,
  });
}

function client(over: Record<string, Answer> = {}): HyllaClient {
  return desk(over).client;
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

/**
 * The first line `press` folds, checked to be the whole line and to have the
 * drawn arrow lead every control of its own: where the line cannot hold them
 * all, the controls wrap under it, never the arrow alone.
 */
function headLedByArrow(press: HTMLElement): HTMLElement {
  const head = press.closest<HTMLElement>("[data-entry-head]");
  if (head === null) throw new Error("the button is on no first line");
  expect(head.hasAttribute("data-fold-bar")).toBe(true);
  expect(head.firstElementChild).toBe(press);
  const parts = head.querySelectorAll(
    "[data-fold-controls] button, [data-fold-controls] [role=group], [data-fold-arrow]",
  );
  expect(parts[0]?.hasAttribute("data-fold-arrow")).toBe(true);
  return head;
}

/** The one entry in the thread holding `words`. */
function entryWith(words: string): HTMLElement {
  const el = screen.getByText(words).closest<HTMLElement>("[data-entry-id]");
  if (el === null) throw new Error(`no entry holds ${words}`);
  return el;
}

describe("one fold control on a card (DL-546 item 1)", () => {
  it("folds the card's Details with the shared arrow, never a disclosure triangle", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const panel = screen.getByTestId("kanban-card-detail");
    expect(panel.querySelector("details, summary")).toBeNull();
    const arrow = within(panel).getByRole("button", { name: "Show details" });
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    const body = within(panel).getByText("The card's own words.");
    expect(body.closest("[hidden]")).not.toBeNull();
    fireEvent.click(arrow);
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    expect(arrow.getAttribute("aria-label")).toBe("Hide details");
    expect(body.closest("[hidden]")).toBeNull();
  });

  it("folds each comment with the same arrow, leading the controls of its first line", () => {
    // The last comment, which the card opens on (DL-613).
    const card = boardCard();
    card.comments = [...card.comments].reverse();
    render(<KanbanCardDetail card={card} client={client()} {...props} />);
    const entry = entryWith("Plain words only.");
    const arrow = within(entry).getByRole("button", {
      name: "Hide comment by builder",
    });
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    // Its line holds who wrote it, so a folded comment still says whose it is.
    const head = headLedByArrow(arrow);
    expect(head.textContent).toContain("builder");
    fireEvent.click(arrow);
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(
      within(entry).getByText("Plain words only.").closest("[hidden]"),
    ).not.toBeNull();
    expect(within(entry).getByText("builder").closest("[hidden]")).toBeNull();
  });

  // Layout is the browser's (the real-app tier measures it at 800x600): this
  // says what it is asked to draw. The arrow leads, so the switch wraps under
  // it rather than leave it alone on a line; the last control keeps clear of
  // the focus ring at the bar's right edge.
  it("leads a comment's Rendered and Raw switch with its fold arrow, the switch clear of the ring", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const entry = entryWith("bold");
    const arrow = within(entry).getByRole("button", {
      name: /comment by reviewer$/,
    });
    const head = headLedByArrow(arrow);
    const controls = head.querySelector("[data-fold-controls]");
    expect(controls).not.toBeNull();
    const drawn = head.querySelector("[data-fold-arrow]")?.parentElement;
    expect(drawn?.nextElementSibling).toBe(controls);
    expect((controls?.getAttribute("class") ?? "").split(/\s+/)).toContain(
      "mr-3",
    );
    expect(
      within(controls as HTMLElement).getByRole("group", {
        name: "Show comment by reviewer as",
      }),
    ).toBeTruthy();
  });

  it("offers Rendered and Raw only on text whose Markdown changes how it shows", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    expect(
      within(entryWith("Plain words only.")).queryByRole("group", {
        name: /as$/,
      }),
    ).toBeNull();
    const marked = screen
      .getByText("bold")
      .closest<HTMLElement>("[data-entry-id]") as HTMLElement;
    expect(
      within(marked).getByRole("group", {
        name: "Show comment by reviewer as",
      }),
    ).toBeTruthy();
  });

  it("folds a question's full text with the same arrow", () => {
    const shown = boardCard({
      questions: [
        {
          id: Q,
          author: "orchestrator",
          title: "Which layout?",
          body: "The long reasons behind it.",
          caused_by: null,
          answers: [],
        },
      ],
    });
    render(<KanbanCardDetail card={shown} client={client()} {...props} />);
    const panel = screen.getByTestId("kanban-card-detail");
    expect(panel.querySelector("details, summary")).toBeNull();
    const item = screen.getByRole("listitem", { name: "Which layout?" });
    const arrow = within(item).getByRole("button", {
      name: "Show full question Which layout?",
    });
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    const reasons = within(item).getByText("The long reasons behind it.");
    expect(reasons.closest("[hidden]")).not.toBeNull();
    fireEvent.click(arrow);
    expect(reasons.closest("[hidden]")).toBeNull();
  });

  it("folds each question in the thread with the same arrow as a comment, leading its asked-by line's controls", () => {
    const shown = boardCard({
      questions: [
        {
          id: Q,
          author: "orchestrator",
          title: "Which layout?",
          body: "Pick one of the two.",
          caused_by: null,
          answers: [
            { id: "a-1", author: "developer", body: "The narrow one." },
          ],
        },
      ],
    });
    render(<KanbanCardDetail card={shown} client={client()} {...props} />);
    const item = screen.getByRole("listitem", { name: "Which layout?" });
    // Answered, it opens folded (DL-613).
    const arrow = within(item).getByRole("button", {
      name: "Show question by orchestrator",
    });
    const reply = within(item).getByText("The narrow one.");
    expect(reply.closest("[hidden]")).not.toBeNull();
    fireEvent.click(arrow);
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    expect(arrow.getAttribute("aria-label")).toBe(
      "Hide question by orchestrator",
    );
    const head = headLedByArrow(arrow);
    expect(head.textContent).toContain("asked by orchestrator");
    expect(reply.closest("[hidden]")).toBeNull();
    fireEvent.click(arrow);
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(arrow.getAttribute("aria-label")).toBe(
      "Show question by orchestrator",
    );
    expect(reply.closest("[hidden]")).not.toBeNull();
    // Folded, it still says what it asks and who asked.
    expect(within(item).getByText("Which layout?").closest("[hidden]")).toBe(
      null,
    );
    expect(head.closest("[hidden]")).toBeNull();
  });
});

/** The bar a fold arrow sits on. */
function barOf(arrow: HTMLElement): HTMLElement {
  const bar = arrow.closest<HTMLElement>("[data-fold-bar]");
  if (bar === null) throw new Error("the arrow is on no fold bar");
  return bar;
}

describe("a fold on a card opens from its whole bar (DL-564)", () => {
  it.each([
    ["its word", () => screen.getByText("Details")],
    [
      "the room between",
      () => barOf(screen.getByRole("button", { name: /details$/ })),
    ],
  ])("the card's Details opens and closes from %s", (_, part) => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const arrow = screen.getByRole("button", { name: "Show details" });
    const body = screen.getByText("The card's own words.");
    expect(body.closest("[hidden]")).not.toBeNull();
    fireEvent.click(part());
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    expect(body.closest("[hidden]")).toBeNull();
    fireEvent.click(part());
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(body.closest("[hidden]")).not.toBeNull();
  });

  it("a comment folds from its author's name, and its Rendered/Raw switch never folds it", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const entry = screen
      .getByText("bold")
      .closest<HTMLElement>("[data-entry-id]") as HTMLElement;
    const arrow = within(entry).getByRole("button", {
      name: "Hide comment by reviewer",
    });
    const raw = within(entry).getByRole("button", { name: "Raw" });
    fireEvent.click(raw);
    expect(raw.getAttribute("aria-pressed")).toBe("true");
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(within(entry).getByText("reviewer"));
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(arrow.getAttribute("aria-label")).toBe("Show comment by reviewer");
  });

  it("a question opens and folds from its asked-by line", () => {
    const shown = boardCard({
      questions: [
        {
          id: Q,
          author: "orchestrator",
          title: "Which layout?",
          body: "Pick one of the two.",
          caused_by: null,
          answers: [
            { id: "a-1", author: "developer", body: "The narrow one." },
          ],
        },
      ],
    });
    render(<KanbanCardDetail card={shown} client={client()} {...props} />);
    const item = screen.getByRole("listitem", { name: "Which layout?" });
    const arrow = within(item).getByRole("button", {
      name: "Show question by orchestrator",
    });
    fireEvent.click(within(item).getByText(/asked by orchestrator/));
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    expect(
      within(item).getByText("The narrow one.").closest("[hidden]"),
    ).toBeNull();
    fireEvent.click(within(item).getByText(/asked by orchestrator/));
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(
      within(item).getByText("The narrow one.").closest("[hidden]"),
    ).not.toBeNull();
  });
});

// A real-app spec holds the fold's element between finding and pressing it, so
// which reads replace that element decides whether its press can go stale.
describe("the pinned box's fold as a card's thread arrives", () => {
  const asked = {
    id: Q,
    author: "orchestrator",
    title: "Which layout?",
    body: "",
    caused_by: null,
    answers: [],
  };
  const fold = (form: string) =>
    within(screen.getByTestId(form)).getByTestId("composer-fold");

  it("a question's arrival replaces the comment box's fold with the reply box's", () => {
    const c = client();
    const { rerender } = render(
      <KanbanCardDetail card={boardCard()} client={c} {...props} />,
    );
    const before = fold("kanban-comment-form");
    rerender(
      <KanbanCardDetail
        card={boardCard({ questions: [asked], updated_seq: 2 })}
        client={c}
        {...props}
      />,
    );
    expect(before.isConnected).toBe(false);
    expect(screen.queryByTestId("kanban-comment-form")).toBeNull();
    expect(fold("kanban-answer-form").isConnected).toBe(true);
  });

  it("the reply box's fold stays one element through a light read, the whole read and a new version", () => {
    const c = client();
    const { rerender } = render(
      <KanbanCardDetail
        card={boardCard({ questions: [asked], thread_held: false })}
        client={c}
        {...props}
      />,
    );
    const press = fold("kanban-answer-form");
    for (const next of [
      {
        questions: [{ ...asked, body: "The long reasons." }],
        thread_held: true,
      },
      {
        questions: [{ ...asked, body: "The long reasons." }],
        thread_held: true,
        thread_stale: true,
        version: "v2",
        to: ["developer"],
      },
    ]) {
      rerender(
        <KanbanCardDetail card={boardCard(next)} client={c} {...props} />,
      );
      expect(fold("kanban-answer-form")).toBe(press);
    }
  });
});

describe("the card's one bar draws no fold arrow (DL-607 item 1)", () => {
  it("allows a title selection without folding, then permits an ordinary click", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const press = screen.getByTestId("kanban-card-head-toggle");
    const selection = document.getSelection();
    if (selection === null) throw new Error("no document selection");
    onTestFinished(() => selection.removeAllRanges());
    expect(fireEvent.mouseDown(press, { button: 0 })).toBe(true);
    // jsdom has no native drag; only the real-app suite proves selection.
    const range = document.createRange();
    range.selectNodeContents(press);
    selection.removeAllRanges();
    selection.addRange(range);
    fireEvent.mouseUp(press);
    fireEvent.click(press, { detail: 1 });
    expect(selection.toString()).toBe("Fold everything");
    expect(press.getAttribute("aria-expanded")).toBe("false");

    fireEvent.mouseDown(press, { button: 0 });
    selection.removeAllRanges();
    fireEvent.mouseUp(press);
    fireEvent.click(press, { detail: 1 });
    expect(press.getAttribute("aria-expanded")).toBe("true");
  });

  it("returns an ordinary title click to the typing field, not a text drag", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    openPinnedBox();
    const box = within(screen.getByTestId("kanban-comment-form")).getByRole(
      "textbox",
    );
    const press = screen.getByTestId("kanban-card-head-toggle");
    box.focus();
    expect(fireEvent.mouseDown(press, { button: 0 })).toBe(true);
    // Supply the focus change jsdom's mouse default does not implement.
    press.focus();
    fireEvent.mouseUp(press);
    fireEvent.click(press, { detail: 1 });
    expect(document.activeElement).toBe(box);
    expect(press.getAttribute("aria-expanded")).toBe("true");

    box.focus();
    fireEvent.mouseDown(press, { button: 0 });
    press.focus();
    const selection = document.getSelection();
    if (selection === null) throw new Error("no document selection");
    onTestFinished(() => selection.removeAllRanges());
    const range = document.createRange();
    range.selectNodeContents(press);
    selection.removeAllRanges();
    selection.addRange(range);
    fireEvent.mouseUp(press);
    fireEvent.click(press, { detail: 1 });
    expect(document.activeElement).toBe(press);
    expect(selection.toString()).toBe("Fold everything");
    expect(press.getAttribute("aria-expanded")).toBe("true");
    // Keyboard activation must still toggle even with title text selected.
    fireEvent.click(press, { detail: 0 });
    expect(press.getAttribute("aria-expanded")).toBe("false");
  });

  it("is back, the title that opens and folds the header, and the actions, each keeping its own press", async () => {
    const onClose = vi.fn();
    render(
      <KanbanCardDetail
        card={boardCard()}
        client={client()}
        {...props}
        onClose={onClose}
      />,
    );
    const panel = screen.getByTestId("kanban-card-detail");
    const bar = screen.getByTestId("kanban-card-bar");
    const head = () => panel.getAttribute("data-card-head");
    expect(bar.querySelector("[data-fold-arrow]")).toBeNull();
    expect(bar.hasAttribute("data-fold-bar")).toBe(false);
    // One title, and it is the press.
    const titles = within(panel).getAllByText("Fold everything");
    expect(titles).toHaveLength(1);
    const press = screen.getByTestId("kanban-card-head-toggle");
    expect(titles[0]).toBe(press);
    expect(head()).toBe("hidden");
    fireEvent.click(press);
    expect(head()).toBe("shown");
    // The actions keep their press: none folds the header or closes the card.
    await pickCardAction("Archive…", bar);
    expect(head()).toBe("shown");
    expect(onClose).not.toHaveBeenCalled();
    const ask = await screen.findByRole("alertdialog");
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    fireEvent.click(within(bar).getByRole("button", { name: "Back" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("an open card's sections (DL-610 items 2 and 3)", () => {
  const withEverything = () =>
    boardCard({
      attachments: [
        {
          attachment_id: "hylla.work@main/attachment/notes",
          file_name: "notes.md",
          size: 7,
          sha256: "0".repeat(64),
          media_type: "text/markdown",
          author: "orchestrator",
        },
      ],
      outcomes: [{ id: "o-1", author: "builder", body: "Shipped." }],
    });

  it("draws Details first, touching the header, with no room above it", () => {
    render(
      <KanbanCardDetail card={withEverything()} client={client()} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    const details = within(body)
      .getByRole("button", { name: "Show details" })
      .closest("[data-fold]");
    expect(body.firstElementChild).toBe(details);
    // No top padding and no margin on Details: it starts at the header's edge.
    expect(body.className).not.toMatch(/(^|\s)(pt|py|p)-\S+/);
    expect(details?.className ?? "").not.toMatch(/(^|\s)(mt|my|m)-\S+/);
  });

  it("puts Comments below Details, and every section folds and unfolds", () => {
    render(
      <KanbanCardDetail card={withEverything()} client={client()} {...props} />,
    );
    const body = screen.getByTestId("kanban-card-body");
    const details = within(body).getByRole("button", { name: "Show details" });
    const comments = within(body).getByRole("heading", {
      name: "Comments (2)",
    });
    expect(
      details.compareDocumentPosition(comments) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // Open at first only where the card opens: on its last comment (DL-613).
    for (const [what, inside, open] of [
      ["comments", "bold", true],
      ["linked files", "notes.md", false],
      ["outcome", "Shipped.", false],
    ] as const) {
      const arrow = within(body).getByRole("button", {
        name: `${open ? "Hide" : "Show"} ${what}`,
      });
      const shown = within(body).getAllByText(inside, { exact: false })[0];
      expect(shown.closest("[hidden]") === null).toBe(open);
      fireEvent.click(arrow);
      expect(arrow.getAttribute("aria-expanded")).toBe(String(!open));
      expect(arrow.getAttribute("aria-label")).toBe(
        `${open ? "Show" : "Hide"} ${what}`,
      );
      expect(shown.closest("[hidden]") === null).toBe(!open);
      // Folded, the section still says what it is.
      fireEvent.click(arrow);
      expect(shown.closest("[hidden]") === null).toBe(open);
    }
  });
});

/** Opens the shared arrow named "Show more" in `alert`, checking it hides `words` first. */
function opensMore(alert: HTMLElement, words: string): void {
  const arrow = within(alert).getByRole("button", { name: "Show more" });
  expect(arrow.getAttribute("aria-expanded")).toBe("false");
  const full = within(alert).getByText(words);
  expect(full.closest("[hidden]")).not.toBeNull();
  fireEvent.click(arrow);
  expect(arrow.getAttribute("aria-expanded")).toBe("true");
  expect(full.closest("[hidden]")).toBeNull();
}

describe("an error box's More on a card is the same arrow (DL-546 item 1)", () => {
  it("a refused comment folds its full reason with the shared arrow", async () => {
    const c = client({
      hylla_card_comment: () => {
        throw {
          error: "The comment was refused.",
          detail: "Why: the card was archived.",
        };
      },
    });
    render(<KanbanCardDetail card={boardCard()} client={c} {...props} />);
    openPinnedBox();
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Mine." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    const alert = await within(form).findByText("Comment not saved");
    opensMore(
      alert.closest<HTMLElement>('[data-tone="error"]') as HTMLElement,
      "Why: the card was archived.",
    );
  });

  // Card f47e31dd: as the refused file's does, a refused comment's dismiss
  // keeps focus in the box being typed in, so the phone's keyboard stays.
  it("a refused comment's dismiss keeps focus in the box, and a tap dismisses it once", async () => {
    const c = client({
      hylla_card_comment: () => {
        throw { error: "The comment was refused." };
      },
    });
    render(<KanbanCardDetail card={boardCard()} client={c} {...props} />);
    openPinnedBox();
    const form = screen.getByTestId("kanban-comment-form");
    const box = within(form).getByRole("textbox");
    fireEvent.change(box, { target: { value: "Mine." } });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await within(form).findByText("Comment not saved");
    box.focus();
    const dismiss = within(form).getByRole("button", {
      name: "Dismiss this error",
    });
    expect(fireEvent.mouseDown(dismiss)).toBe(false);
    expect(document.activeElement).toBe(box);
    // A finger's tap, which iOS may end with no click.
    fireEvent.pointerDown(dismiss, { pointerType: "touch", isPrimary: true });
    fireEvent.pointerUp(dismiss, { pointerType: "touch", isPrimary: true });
    fireEvent.touchEnd(dismiss);
    await waitFor(() =>
      expect(within(form).queryByText("Comment not saved")).toBeNull(),
    );
  });

  it("a refused file folds its full reason with the shared arrow", async () => {
    const c = client({
      hylla_attachment_save: () => {
        throw {
          error: "big.mov is over the limit.",
          detail: "File: /work/big.mov\nLimit: 10 MB",
        };
      },
    });
    render(<KanbanCardDetail card={boardCard()} client={c} {...props} />);
    const form = screen.getByTestId("kanban-comment-form");
    await within(form).findByText(/Saves to/);
    const input = within(form).getByTestId(
      "add-files-input",
    ) as HTMLInputElement;
    Object.defineProperty(input, "files", {
      value: [new File(["x"], "big.mov")],
      configurable: true,
    });
    fireEvent.change(input);
    const alert = await within(form).findByRole("alert");
    opensMore(alert, "File: /work/big.mov Limit: 10 MB");
  });
});

describe("the card's own files", () => {
  it("says they are links the board keeps no copy of, never that nothing is copied", () => {
    const shown = boardCard({
      attachments: [
        {
          attachment_id: "f1",
          file_name: "shot.png",
          size: 3,
          sha256: "a".repeat(64),
          media_type: "image/png",
          author: "developer",
          folder: "/work/hylla/.hylla/attachments",
        },
      ],
    });
    render(<KanbanCardDetail card={shown} client={client()} {...props} />);
    const files = screen.getByRole("region", { name: /^Linked files/ });
    expect(files.textContent).toContain(LINK_NOTE);
    expect(files.textContent).not.toContain("Nothing is copied");
  });
});

describe("the pinned box's +", () => {
  it("with no project open, says why before anything is picked", () => {
    useWorkingFolder.getState().set(null);
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const form = screen.getByTestId("kanban-comment-form");
    const plus = within(form).getByTestId("add-files-button");
    const why = within(form).getByText(NO_PROJECT);
    expect(why.className).not.toContain("sr-only");
    // Beside Send, on Send's line.
    expect(plus.closest("[data-composer-send-row]")).not.toBeNull();
  });

  it("shows a refused file above the box it was added to, inside the box's own area", async () => {
    const c = client({
      hylla_attachment_save: () => {
        throw "big.mov is over the limit.";
      },
    });
    render(<KanbanCardDetail card={boardCard()} client={c} {...props} />);
    openPinnedBox();
    const form = screen.getByTestId("kanban-comment-form");
    await within(form).findByText(/Saves to/);
    const input = within(form).getByTestId(
      "add-files-input",
    ) as HTMLInputElement;
    Object.defineProperty(input, "files", {
      value: [new File(["x"], "big.mov")],
      configurable: true,
    });
    fireEvent.change(input);
    const alert = await within(form).findByRole("alert");
    expect(alert.textContent).toContain("big.mov is over the limit.");
    const box = within(form).getByRole("textbox");
    // The box follows the alert: the alert is above it, never under Send.
    expect(
      alert.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // The + stays where it was, beside Send.
    expect(
      within(form)
        .getByTestId("add-files-button")
        .closest("[data-composer-send-row]"),
    ).not.toBeNull();
  });
});

describe("a comment this reader sends", () => {
  it("is brought into view once the board shows it", async () => {
    const seen = vi.fn();
    Element.prototype.scrollIntoView = function (this: Element) {
      seen(this.getAttribute("data-entry-id"));
    };
    // jsdom has none of its own; taken away again even when the test fails.
    onTestFinished(() => {
      delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    });
    const d = desk();
    const c = d.client;
    const { rerender } = render(
      <KanbanCardDetail card={boardCard()} client={c} {...props} />,
    );
    openPinnedBox();
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Mine." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Comment saved.",
      ),
    );
    const withMine = boardCard();
    withMine.comments = [
      ...withMine.comments,
      { id: "c-new", author: "developer", body: "Mine." },
    ];
    rerender(<KanbanCardDetail card={withMine} client={c} {...props} />);
    await waitFor(() => expect(seen).toHaveBeenCalledWith("c-new"));
  });
});
