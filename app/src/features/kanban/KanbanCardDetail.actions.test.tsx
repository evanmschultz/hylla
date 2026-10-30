// @vitest-environment jsdom

import { goBack } from "@/lib/back";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type AttachmentTrust,
  createHyllaClient,
  type KanbanAttachment,
  type KanbanColumn,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DraftBoard } from "./boardDraft.test-support";
import { pickCardAction } from "./cardActions.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

// The card, its menu, its file open and Hylla's own client run for real. Only
// the desktop answers, through Tauri's own IPC mock, at the true boundary.
// Installed before any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/** Every command the card sent the desktop, with its arguments. */
let sent: { cmd: string; args: unknown }[] = [];
/** How the desktop answers each command; a thrown value is its refusal. */
let desktop: Record<string, (args: unknown) => unknown> = {};

beforeEach(() => {
  stubDraftStorage();
  sent = [];
  desktop = {};
  mockWindows("main");
  // Event listens (the card's file drop zone) go to Tauri's own event mock,
  // as in the app; everything else is a command the desktop answers.
  // The box's draft, kept as the desktop keeps it, is no card action: kept
  // apart from what the card sent.
  const drafts = new DraftBoard().answers();
  mockIPC(
    (cmd, args) => {
      const draft = drafts[cmd];
      if (draft !== undefined) return draft(args as Record<string, unknown>);
      sent.push({ cmd, args });
      const answer = desktop[cmd];
      if (answer === undefined) throw `the test's desktop has no ${cmd}`;
      return answer(args);
    },
    { shouldMockEvents: true },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const ID = "hylla.work@main/card/release";
const COLUMNS: KanbanColumn[] = [
  { name: "backlog", label: "Backlog", position: 0 },
  { name: "waiting_on_human", label: "Waiting on you", position: 1 },
  { name: "done", label: "Done", position: 2 },
];

const NOTES: KanbanAttachment = {
  attachment_id: "hylla.work@main/attachment/notes",
  file_name: "notes.md",
  size: 7,
  sha256: "0".repeat(64),
  media_type: "text/markdown",
  author: "orchestrator",
};

function boardCard(): KanbanFreeCard {
  return {
    id: ID,
    title: "Release name",
    column: "waiting_on_human",
    branch: null,
    body: "",
    attachments: [NOTES],
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 3,
    comments: [],
    questions: [],
    outcomes: [],
  };
}

function facts(state: AttachmentTrust["state"]): AttachmentTrust {
  return {
    attachment_id: NOTES.attachment_id,
    state,
    file_name: "notes.md",
    path: "/work/notes.md",
    size: 7,
    media_type: "text/markdown",
    sha256: "0".repeat(64),
    attached_by: "orchestrator",
    attached_to: "card",
    card_title: "Release name",
  };
}

function open(
  props: { onOpenFile?: (path: string) => void; shown?: boolean } = {},
) {
  const told = {
    onClose: vi.fn(),
    onDeleted: vi.fn(),
    onArchived: vi.fn(),
    onMoved: vi.fn(),
  };
  const view = render(
    <KanbanCardDetail
      card={boardCard()}
      columns={COLUMNS}
      client={createHyllaClient({ transport: { kind: "tauri" } })}
      onAnswered={vi.fn()}
      {...told}
      {...props}
    />,
  );
  return { ...told, view };
}

const pick = (item: string) => pickCardAction(item);

/** What the header says the card's column is. */
const status = () =>
  screen
    .getByRole("region", { name: "Release name" })
    .querySelector('[data-slot="card-description"]')?.textContent;

describe("the card actions control", () => {
  it("moves one column right, then left, each from the version the last move left", async () => {
    let version = 1;
    desktop.hylla_card_move = (args) => {
      const { request } = args as { request: { column: string } };
      version += 1;
      return {
        card_id: ID,
        version: `v${version}`,
        column: request.column,
        archived: false,
      };
    };
    const { onMoved } = open();

    await pick("Move right to Done");
    await waitFor(() => expect(status()).toBe("In Done"));
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
      "Moved to Done.",
    );
    await pick("Move left to Waiting on you");
    await waitFor(() => expect(status()).toBe("In Waiting on you"));

    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: ID, card_version: "v1", column: "done" } },
      {
        request: {
          card_id: ID,
          card_version: "v2",
          column: "waiting_on_human",
        },
      },
    ]);
    expect(sent.map((s) => s.cmd)).toEqual([
      "hylla_card_move",
      "hylla_card_move",
    ]);
    expect(onMoved).toHaveBeenCalledTimes(2);
  });

  it("keeps its last move when a board read that holds only the earlier one lands after it", async () => {
    let version = 1;
    desktop.hylla_card_move = (args) => {
      const { request } = args as { request: { column: string } };
      version += 1;
      return {
        card_id: ID,
        version: `v${version}`,
        column: request.column,
        archived: false,
      };
    };
    const { view } = open();

    await pick("Move right to Done");
    await waitFor(() => expect(status()).toBe("In Done"));
    await pick("Move left to Waiting on you");
    await waitFor(() => expect(status()).toBe("In Waiting on you"));
    // A board read sent between the two moves lands now: it holds the first
    // move only, at the version that move left.
    view.rerender(
      <KanbanCardDetail
        card={{ ...boardCard(), version: "v2", column: "done" }}
        columns={COLUMNS}
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    expect(status()).toBe("In Waiting on you");
    await pick("Move right to Done");
    await waitFor(() => expect(status()).toBe("In Done"));
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: ID, card_version: "v1", column: "done" } },
      {
        request: {
          card_id: ID,
          card_version: "v2",
          column: "waiting_on_human",
        },
      },
      { request: { card_id: ID, card_version: "v3", column: "done" } },
    ]);
  });

  it("shows the board's card once the board holds the last move, or once another writer changed it", async () => {
    let version = 1;
    desktop.hylla_card_move = (args) => {
      const { request } = args as { request: { column: string } };
      version += 1;
      return {
        card_id: ID,
        version: `v${version}`,
        column: request.column,
        archived: false,
      };
    };
    const { view } = open();
    const show = (card: KanbanFreeCard) =>
      view.rerender(
        <KanbanCardDetail
          card={card}
          columns={COLUMNS}
          client={createHyllaClient({ transport: { kind: "tauri" } })}
          onAnswered={vi.fn()}
          onClose={vi.fn()}
          onDeleted={vi.fn()}
          onArchived={vi.fn()}
          onMoved={vi.fn()}
        />,
      );

    await pick("Move right to Done");
    await waitFor(() => expect(status()).toBe("In Done"));
    await pick("Move left to Waiting on you");
    await waitFor(() => expect(status()).toBe("In Waiting on you"));
    show({ ...boardCard(), version: "v3", column: "waiting_on_human" });
    expect(status()).toBe("In Waiting on you");
    // Another writer moved it to Backlog since: its version is none of ours.
    show({ ...boardCard(), version: "v9", column: "backlog" });
    expect(status()).toBe("In Backlog");
    await pick("Move right to Waiting on you");
    expect(sent[sent.length - 1]?.args).toEqual({
      request: { card_id: ID, card_version: "v9", column: "waiting_on_human" },
    });
  });

  it("moves to any declared column by name, and offers the end columns no further step", async () => {
    desktop.hylla_card_move = () => ({
      card_id: ID,
      version: "v2",
      column: "backlog",
      archived: false,
    });
    open();
    await pick("Backlog");
    await waitFor(() => expect(status()).toBe("In Backlog"));
    fireEvent.keyDown(screen.getByRole("button", { name: "Card actions" }), {
      key: "Enter",
    });
    const menu = await screen.findByRole("menu");
    expect(
      within(menu)
        .getByRole("menuitem", { name: "Move left" })
        .getAttribute("data-disabled"),
    ).not.toBeNull();
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Move to…" }));
    const columns = await screen.findByTestId("kanban-card-move-to");
    expect(
      within(columns).getByRole("heading", {
        name: "Move “Release name” to",
      }),
    ).toBeTruthy();
    expect(
      within(columns)
        .getAllByRole("button")
        .filter((b) => b.hasAttribute("data-move-column"))
        .map((b) => [
          b.textContent,
          (b as HTMLButtonElement).disabled,
          b.getAttribute("aria-current"),
        ]),
    ).toEqual([
      ["Backlog", true, "true"],
      ["Waiting on you", false, null],
      ["Done", false, null],
    ]);
  });

  it("archives only after asking, and Cancel archives nothing", async () => {
    desktop.hylla_card_archive = () => ({
      card_id: ID,
      version: "v2",
      column: "waiting_on_human",
      archived: true,
    });
    const { onArchived } = open();

    await pick("Archive…");
    const ask = await screen.findByRole("alertdialog", {
      name: "Archive “Release name”?",
    });
    expect(ask.textContent).toContain("Nothing on it is deleted.");
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(ask).getByRole("button", { name: "Cancel" }),
      ),
    );
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(sent).toEqual([]);

    await pick("Archive…");
    const again = await screen.findByRole("alertdialog");
    await act(async () => {
      fireEvent.click(
        within(again).getByRole("button", { name: "Archive card" }),
      );
    });
    expect(sent).toEqual([
      {
        cmd: "hylla_card_archive",
        args: { request: { card_id: ID, card_version: "v1" } },
      },
    ]);
    expect(onArchived).toHaveBeenCalledWith("Release name");
  });

  it("shows a refused move with the desktop's reason, and keeps the card", async () => {
    desktop.hylla_card_move = () => {
      throw `another writer moved it to done first, so card "${ID}" was not changed; reload and try again`;
    };
    const { onMoved } = open();
    await pick("Move right to Done");
    const alert = await screen.findByTestId("kanban-card-actions-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Move refused");
    expect(alert.textContent).toContain(
      "another writer moved it to done first, so card",
    );
    expect(onMoved).not.toHaveBeenCalled();
    expect(status()).toBe("In Waiting on you");
  });
});

/**
 * A card leaving Drafts is sent, so the move says so before and after, and
 * names who gets it (DL-720 item 2). One that names no one is refused by the
 * desktop, in its words, and stays a draft.
 */
describe("a draft's move out of Drafts", () => {
  const WITH_DRAFTS: KanbanColumn[] = [
    ...COLUMNS,
    { name: "drafts", label: "Drafts", position: 3, private: true },
  ];
  const draft = (to: string[]): KanbanFreeCard => ({
    ...boardCard(),
    column: "drafts",
    author: "developer",
    attachments: [],
    to,
  });
  const show = (card: KanbanFreeCard) =>
    render(
      <KanbanCardDetail
        card={card}
        columns={WITH_DRAFTS}
        person="developer"
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );

  it("says it sends, to whom, and says it was sent", async () => {
    desktop.hylla_card_move = () => ({
      card_id: ID,
      version: "v2",
      column: "done",
      archived: false,
    });
    show(draft(["planner", "valv"]));
    await pick("Send to Done: goes to planner and valv");
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Sent to planner and valv. It is in Done now.",
      ),
    );
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: ID, card_version: "v1", column: "done" } },
    ]);
  });

  it("says no one is picked yet, and shows the desktop's refusal when it is tried", async () => {
    desktop.hylla_card_move = () => {
      throw "“Release name” goes to no one yet, so it stays in Drafts. Pick who gets it first, then send it. Nothing was sent";
    };
    show(draft([]));
    await pick("Send to Done: no one picked yet");
    const alert = await screen.findByTestId("kanban-card-actions-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain(
      "goes to no one yet, so it stays in Drafts",
    );
  });

  it("drops the old refusal once a later change to the card lands", async () => {
    desktop.hylla_card_move = () => {
      throw "“Release name” goes to no one yet, so it stays in Drafts. Pick who gets it first, then send it. Nothing was sent";
    };
    desktop.hylla_card_edit = () => ({
      card_id: ID,
      version: "v2",
      column: "drafts",
      archived: false,
    });
    show(draft([]));
    await pick("Send to Done: no one picked yet");
    await screen.findByTestId("kanban-card-actions-error");
    const head = screen.getByTestId("kanban-card-head-toggle");
    if (head.getAttribute("aria-expanded") !== "true") fireEvent.click(head);
    fireEvent.click(
      await screen.findByRole("button", { name: "Edit title and text" }),
    );
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText("Title"), {
      target: { value: "Release name, sharper" },
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Saved the title and text.",
      ),
    );
    expect(screen.queryByTestId("kanban-card-actions-error")).toBeNull();
  });
});

/**
 * The card's actions are ONE "⋯" at the right of its bar, on every size
 * (DL-610 item 1): no named buttons, no "Actions" word, nothing on the left.
 * Nothing is hidden by a width rule, so no size can show another control.
 */
describe("the card's one actions control", () => {
  const actions = () => screen.getByRole("button", { name: "Card actions" });

  it("is one ⋯ button, the bar's last control, and the only action control at any width", () => {
    open();
    const bar = screen.getByTestId("kanban-card-bar");
    const title = within(bar).getByRole("heading", { level: 2 });
    const button = within(bar).getByRole("button", { name: "Card actions" });
    expect(
      title.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(button.getAttribute("aria-haspopup")).toBe("menu");
    // Drawn as the ellipsis alone: no word beside it.
    expect(button.textContent?.trim()).toBe("");
    expect(button.querySelector("svg")).not.toBeNull();
    const controls = within(bar).getAllByRole("button");
    expect(controls[controls.length - 1]).toBe(button);
    for (const name of ["Move", "Archive…", "Delete…", "Actions"])
      expect(within(bar).queryByRole("button", { name })).toBeNull();
    // No width rule hides or swaps it.
    for (
      let el: Element | null = button;
      el !== null && el !== bar;
      el = el.parentElement
    )
      expect(el.className).not.toMatch(/cardbar:hidden/);
    // Whatever the header shows, the button stays on the title's row: the
    // actions never wait in the opened header.
    fireEvent.click(within(bar).getByTestId("kanban-card-head-toggle"));
    expect(
      screen
        .getByTestId("kanban-card-actions")
        .className.includes("basis-full"),
    ).toBe(false);
  });

  it("opens Move left and right, Move to…, Put under a card…, Archive… and Delete…", async () => {
    open();
    fireEvent.keyDown(actions(), { key: "Enter" });
    const menu = await screen.findByRole("menu");
    expect(
      within(menu)
        .getAllByRole("menuitem")
        .map((i) => i.textContent),
    ).toEqual([
      "Move left to Backlog",
      "Move right to Done",
      "Move to…",
      "Pin to top",
      "Put under a card…",
      "Archive…",
      "Delete…",
    ]);
  });

  it("pins to the top of its column, and a pinned card offers Unpin", async () => {
    desktop.hylla_card_pin = (args) => {
      const { request } = args as { request: { pinned: boolean } };
      return {
        card_id: ID,
        version: "v2",
        column: "waiting_on_human",
        archived: false,
        pinned: request.pinned,
      };
    };
    const { onMoved } = open();
    fireEvent.keyDown(actions(), { key: "Enter" });
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitem", {
        name: "Pin to top",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Pinned to the top of Waiting on you.",
      ),
    );
    expect(sent.map((s) => s.args)).toEqual([
      { request: { card_id: ID, card_version: "v1", pinned: true } },
    ]);
    expect(onMoved).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(actions(), { key: "Enter" });
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitem", {
        name: "Unpin",
      }),
    );
    await waitFor(() =>
      expect(sent.slice(-1)[0]?.args).toEqual({
        request: { card_id: ID, card_version: "v2", pinned: false },
      }),
    );
  });

  it("moves from the menu, and asks before archiving or deleting, focus back on the ⋯", async () => {
    desktop.hylla_card_move = () => ({
      card_id: ID,
      version: "v2",
      column: "done",
      archived: false,
    });
    open();
    fireEvent.keyDown(actions(), { key: "Enter" });
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitem", {
        name: "Move right to Done",
      }),
    );
    await waitFor(() => expect(status()).toBe("In Done"));

    for (const [item, name] of [
      ["Archive…", "Archive “Release name”?"],
      ["Delete…", "Delete “Release name”?"],
    ] as const) {
      fireEvent.keyDown(actions(), { key: "Enter" });
      fireEvent.click(
        within(await screen.findByRole("menu")).getByRole("menuitem", {
          name: item,
        }),
      );
      const ask = await screen.findByRole("alertdialog", { name });
      fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(actions()));
    }
    expect(sent.map((s) => s.cmd)).toEqual(["hylla_card_move"]);
  });

  it("opens the column list from Move to…, and back to the ⋯ after", async () => {
    open();
    fireEvent.keyDown(actions(), { key: "Enter" });
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitem", {
        name: "Move to…",
      }),
    );
    const columns = await screen.findByTestId("kanban-card-move-to");
    fireEvent.keyDown(columns, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-card-move-to")).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(actions()));
  });
});

describe("a file the card links", () => {
  const chip = () =>
    screen.getByRole("button", { name: "Open linked file notes.md, 7 B" });

  it("opens a trusted file where every file opens, with no window of the card's own", async () => {
    desktop.hylla_attachment_trust = () => facts("trusted");
    const onOpenFile = vi.fn();
    open({ onOpenFile });
    fireEvent.click(chip());
    await waitFor(() =>
      expect(onOpenFile).toHaveBeenCalledWith(
        "/work/notes.md",
        expect.objectContaining({ mediaType: "text/markdown" }),
      ),
    );
    expect(sent.map((s) => s.args)).toEqual([
      { attachmentId: NOTES.attachment_id },
    ]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText("Back to card")).toBeNull();
  });

  it("asks first about a file never opened, and opens it once trusted", async () => {
    desktop.hylla_attachment_trust = () => facts("unknown");
    desktop.hylla_attachment_trust_set = () => facts("trusted");
    const onOpenFile = vi.fn();
    open({ onOpenFile });
    fireEvent.click(chip());
    const ask = await screen.findByRole("dialog", { name: "Trust this file?" });
    expect(onOpenFile).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(within(ask).getByTestId("file-trust-allow"));
    });
    expect(onOpenFile).toHaveBeenCalledWith(
      "/work/notes.md",
      expect.objectContaining({ mediaType: "text/markdown" }),
    );
    expect(sent.map((s) => s.cmd)).toEqual([
      "hylla_attachment_trust",
      "hylla_attachment_trust_set",
    ]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("opens nothing for a file the person chose not to open, and says so", async () => {
    desktop.hylla_attachment_trust = () => facts("denied");
    const onOpenFile = vi.fn();
    open({ onOpenFile });
    fireEvent.click(chip());
    const said = await screen.findByTestId("file-trust-denied");
    expect(said.textContent).toContain("You chose not to open this file.");
    expect(onOpenFile).not.toHaveBeenCalled();
  });

  it("says where the board runs alone that files open in the app, after asking about trust as the app does", async () => {
    desktop.hylla_attachment_trust = () => facts("trusted");
    open();
    fireEvent.click(chip());
    const said = await screen.findByTestId("card-file-nowhere");
    // One short line that says what to do (DL-521 item 10).
    expect(said.textContent).toBe(
      "Open this card in the Hylla app to see its files.",
    );
    expect(sent.map((s) => s.cmd)).toEqual(["hylla_attachment_trust"]);
  });
});

describe("back while a file is open in front of the card", () => {
  it("is the card's only while the card is on screen", () => {
    const shown = open({ shown: false });
    act(() => {
      goBack();
    });
    expect(shown.onClose).not.toHaveBeenCalled();
    shown.view.rerender(
      <KanbanCardDetail
        card={boardCard()}
        columns={COLUMNS}
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        onAnswered={vi.fn()}
        onClose={shown.onClose}
        onDeleted={shown.onDeleted}
        onArchived={shown.onArchived}
        onMoved={shown.onMoved}
        shown
      />,
    );
    act(() => {
      goBack();
    });
    expect(shown.onClose).toHaveBeenCalledTimes(1);
  });
});
