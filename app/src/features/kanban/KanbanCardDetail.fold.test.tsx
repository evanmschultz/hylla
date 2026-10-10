// @vitest-environment jsdom

import { NO_FOLDER } from "@/features/attachments/AddFiles";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { AttachmentPlace, HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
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
import { type Answer, desktop, type TestDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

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
 * The first line `press` folds, checked to be the whole line and to end with
 * the drawn arrow, after every control of its own.
 */
function headEndingIn(press: HTMLElement): HTMLElement {
  const head = press.closest<HTMLElement>("[data-entry-head]");
  if (head === null) throw new Error("the button is on no first line");
  expect(head.hasAttribute("data-fold-bar")).toBe(true);
  expect(head.firstElementChild).toBe(press);
  const parts = head.querySelectorAll(
    "[data-fold-controls] button, [data-fold-controls] [role=group], [data-fold-arrow]",
  );
  expect(parts[parts.length - 1]?.hasAttribute("data-fold-arrow")).toBe(true);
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

  it("folds each comment with the same arrow, at the right edge of its first line", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const entry = entryWith("Plain words only.");
    const arrow = within(entry).getByRole("button", {
      name: "Hide comment by builder",
    });
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    // Its line holds who wrote it, so a folded comment still says whose it is.
    const head = headEndingIn(arrow);
    expect(head.textContent).toContain("builder");
    fireEvent.click(arrow);
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(
      within(entry).getByText("Plain words only.").closest("[hidden]"),
    ).not.toBeNull();
    expect(within(entry).getByText("builder").closest("[hidden]")).toBeNull();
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

  it("folds each question in the thread with the same arrow as a comment, at the end of its asked-by line", () => {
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
      name: "Hide question by orchestrator",
    });
    expect(arrow.getAttribute("aria-expanded")).toBe("true");
    const head = headEndingIn(arrow);
    expect(head.textContent).toContain("asked by orchestrator");
    const reply = within(item).getByText("The narrow one.");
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

  it("a question folds from its asked-by line", () => {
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
      name: "Hide question by orchestrator",
    });
    fireEvent.click(within(item).getByText(/asked by orchestrator/));
    expect(arrow.getAttribute("aria-expanded")).toBe("false");
    expect(
      within(item).getByText("The narrow one.").closest("[hidden]"),
    ).not.toBeNull();
  });
});

describe("the card's header is a fold bar (DL-564)", () => {
  /** The header's one button, its bar, and whether the header is open. */
  function header() {
    const panel = screen.getByTestId("kanban-card-detail");
    const press = screen.getByTestId("kanban-card-head-toggle");
    const bar = press.closest<HTMLElement>("[data-fold-bar]");
    if (bar === null) throw new Error("the header's arrow is on no fold bar");
    return {
      panel,
      press,
      bar,
      head: () => panel.getAttribute("data-card-head"),
    };
  }

  it("open, its top row is the bar: the room beside the card's actions folds it, and the actions keep their press", () => {
    const onClose = vi.fn();
    render(
      <KanbanCardDetail
        card={boardCard()}
        client={client()}
        {...props}
        onClose={onClose}
      />,
    );
    const { panel, press, bar, head } = header();
    expect(head()).toBe("shown");
    expect(press.tagName).toBe("BUTTON");
    expect(press.getAttribute("aria-expanded")).toBe("true");
    expect(press.getAttribute("aria-label")).toBe("Hide header");
    // Back is the board header's arrow (DL-557 item 3), not the card's.
    expect(within(panel).queryByRole("button", { name: /Back/ })).toBeNull();
    // The card's actions sit on the bar, and keep their press.
    const actions = within(bar).getByRole("button", { name: /Card actions/ });
    fireEvent.click(actions);
    expect(onClose).not.toHaveBeenCalled();
    expect(head()).toBe("shown");

    fireEvent.click(bar);
    expect(head()).toBe("hidden");
    expect(press.getAttribute("aria-expanded")).toBe("false");
    expect(press.getAttribute("aria-label")).toBe("Show header");
  });

  it("folded, its one line is the bar: the title opens it", () => {
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const { bar, head } = header();
    fireEvent.click(bar);
    expect(head()).toBe("hidden");
    // One title, on the folded line.
    const titles = within(
      screen.getByTestId("kanban-card-detail"),
    ).getAllByText("Fold everything");
    expect(titles).toHaveLength(1);
    expect(header().bar.contains(titles[0] as HTMLElement)).toBe(true);
    fireEvent.click(titles[0] as HTMLElement);
    expect(head()).toBe("shown");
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
  it("with no folder open, is held back and says why before anything is picked", () => {
    useWorkingFolder.getState().set(null);
    render(
      <KanbanCardDetail card={boardCard()} client={client()} {...props} />,
    );
    const form = screen.getByTestId("kanban-comment-form");
    const plus = within(form).getByTestId("add-files-button");
    expect(plus.hasAttribute("disabled")).toBe(true);
    const why = within(form).getByText(NO_FOLDER);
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
