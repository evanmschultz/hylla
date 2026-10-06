// @vitest-environment jsdom

import { NO_FOLDER } from "@/features/attachments/AddFiles";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type AttachmentPlace,
  type HyllaClient,
  HyllaClientError,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { useWorkingFolder } from "@/lib/workingFolder";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LINK_NOTE } from "./Attachments";
import { KanbanCardDetail } from "./KanbanCardDetail";

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useWorkingFolder.getState().set(null);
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
};

function client(over: Partial<HyllaClient> = {}): HyllaClient {
  return {
    attachmentPlace: vi.fn(async () => PLACE),
    attachmentSave: vi.fn(),
    kanbanCardComment: vi.fn(async () => ({
      node_id: "c-new",
      card_id: CARD,
      attached: 0,
    })),
    kanbanCardAnswer: vi.fn(),
    kanbanCardDelete: vi.fn(),
    ...over,
  } as unknown as HyllaClient;
}

const props = {
  onAnswered: vi.fn(),
  onClose: vi.fn(),
  onDeleted: vi.fn(),
  onArchived: vi.fn(),
  onMoved: vi.fn(),
};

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
    const head = arrow.parentElement as HTMLElement;
    expect(head.textContent).toContain("builder");
    expect(head.lastElementChild).toBe(arrow);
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
    fireEvent.click(arrow);
    expect(
      within(item).getByText("The long reasons behind it.").closest("[hidden]"),
    ).toBeNull();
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
      attachmentSave: vi.fn(async () => {
        throw new HyllaClientError("tauri", "big.mov is over the limit.");
      }),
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
    const c = client();
    const { rerender } = render(
      <KanbanCardDetail card={boardCard()} client={c} {...props} />,
    );
    const form = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Mine." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
    await waitFor(() => expect(c.kanbanCardComment).toHaveBeenCalled());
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
    // jsdom has none of its own.
    delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  });
});
