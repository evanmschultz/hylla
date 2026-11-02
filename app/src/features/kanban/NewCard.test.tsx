// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { INK_DISCARD, INK_READ } from "@/features/ink/handwriting";
import { PICTURE_HOLDS_SEND } from "@/features/ink/InkSays";
import { resetKeptInkForTests } from "@/features/ink/keptInk";
import {
  attachedPicture,
  freshInkPath,
  KEPT_PNG,
  keptInkAnswers,
  later,
  longEnoughToHash,
  onAnIpad,
  writeByHand,
} from "@/features/ink/keptInk.test-support";
import { useLeftInk } from "@/features/ink/leftInk";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  type HyllaClient,
  HyllaClientError,
  type KanbanColumn,
} from "@/lib/hylla";
import { RemoteError } from "@/lib/remote/rpcClient";
import { useWorkingFolder } from "@/lib/workingFolder";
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
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import { NewCardPanel } from "./NewCard";

// The panel, its file picker and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock. Its attachment commands are
// the shared fake the real-app tier checks against a real desktop.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  clearMocks();
  resetKeptInkForTests();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const COLUMNS: KanbanColumn[] = [
  { name: "done", label: "Done", position: 30 },
  { name: "todo", label: "To do", position: 10 },
];

const FOLDER = "/work/hylla/.hylla/attachments";

/**
 * The desktop: a git project at /work/hylla whose files go in its own
 * `.hylla/attachments`, making cards with `create`.
 */
function desk(
  create: Answer = () => ({
    node_id: "hylla.work@main/card/new",
    card_id: "hylla.work@main/card/new",
    attached: 1,
  }),
  more: Record<string, Answer> = {},
) {
  const d = desktop({ hylla_card_create: create, ...more });
  const files = new FakeAttachments("/work/hylla", true);
  answerAttachments(files);
  return { ...d, files };
}

/** Whom the board says a new card goes to unless picked otherwise. */
const DEFAULT_TO = ["lead", "reviewer"];

/** A board with two columns that are the person's alone, Drafts first. */
const WITH_DRAFTS: KanbanColumn[] = [
  ...COLUMNS,
  { name: "ideas", label: "Ideas", position: 50, private: true },
  { name: "drafts", label: "Drafts", position: 40, private: true },
];

function open(
  c: HyllaClient,
  defaults: readonly string[] = DEFAULT_TO,
  known: {
    participants?: readonly string[];
    aliases?: Record<string, string>;
  } = {},
  columns: KanbanColumn[] = COLUMNS,
) {
  const onCreated = vi.fn();
  const onClose = vi.fn();
  render(
    <NewCardPanel
      client={c}
      columns={columns}
      person="developer"
      recipientsDefault={defaults}
      participants={known.participants}
      aliases={known.aliases}
      onClose={onClose}
      onCreated={onCreated}
    />,
  );
  const form = screen.getByTestId("kanban-new-card-form");
  return { form, onCreated, onClose };
}

describe("a new card", () => {
  it("is made in the first column with its title, Details and the files added in the composer", async () => {
    const d = desk();
    const { form, onCreated } = open(d.client);
    // The title is where the person starts.
    expect(document.activeElement).toBe(within(form).getByLabelText("Title"));
    expect(
      within(screen.getByTestId("kanban-new-card-column")).getByText("To do"),
    ).toBeTruthy();
    const create = within(form).getByRole("button", { name: "Create card" });
    expect(create.hasAttribute("aria-disabled")).toBe(true);

    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "  Fix the login  " },
    });
    fireEvent.change(within(form).getByLabelText("Details"), {
      target: { value: "It fails on the phone." },
    });
    const group = within(form).getByTestId("add-files");
    await within(group).findByText("Saves to hylla/.hylla/attachments");
    const input = within(group).getByTestId(
      "add-files-input",
    ) as HTMLInputElement;
    Object.defineProperty(input, "files", {
      value: [new File(["png"], "shot.png", { type: "image/png" })],
      configurable: true,
    });
    fireEvent.change(input);
    await within(form).findByText("shot.png");

    fireEvent.click(create);
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: {
            key: expect.stringMatching(/^[0-9a-f-]{36}$/),
            title: "Fix the login",
            body: "It fails on the phone.",
            column: "todo",
            to: DEFAULT_TO,
            attachments: [`${FOLDER}/shot.png`],
          },
        },
      ]),
    );
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        "Fix the login",
        "hylla.work@main/card/new",
      ),
    );
    // The file was saved for this card, under the key it is made with: one
    // taken out before Create is then removed from the project once the card
    // lands, and a save sent again is the file already saved.
    const [{ request }] = d.calls("hylla_card_create") as [
      { request: { key: string } },
    ];
    expect(d.files.parts.map((p) => p.send)).toEqual([request.key]);
  });

  it("keeps what was typed when it is refused, and says why", async () => {
    const d = desk(() => {
      throw { error: "That column is not on this board. Pick another." };
    });
    const { form, onCreated } = open(d.client);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    const alert = await within(form).findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toContain("Card not saved");
    expect(alert.textContent).toContain(
      "That column is not on this board. Pick another.",
    );
    expect(onCreated).not.toHaveBeenCalled();
    expect(
      (within(form).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Plan");
  });

  it("keeps who it goes to with its title, when the form is drawn afresh, until the card is made", async () => {
    const first = open(desk().client);
    fireEvent.change(within(first.form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    fireEvent.click(
      within(first.form).getByRole("button", { name: "Remove lead" }),
    );
    cleanup();

    const d = desk();
    const { form } = open(d.client);
    expect(
      (within(form).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Plan");
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        { request: expect.objectContaining({ to: ["reviewer"] }) },
      ]),
    );
    // Made: the next new card starts at the default again.
    cleanup();
    const next = open(desk().client);
    expect(
      within(within(next.form).getByRole("group", { name: "To" }))
        .getAllByRole("button", { name: /^Remove / })
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Remove lead", "Remove reviewer"]);
  });

  it("starts addressed to the default recipients, each a chip with its own named ×", () => {
    const { form } = open(desk().client, ["lead", "developer", "reviewer"]);
    const to = within(form).getByRole("group", { name: "To" });
    // The person is never offered: nobody sends to themself.
    expect(
      within(to)
        .getAllByRole("button", { name: /^Remove / })
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Remove lead", "Remove reviewer"]);
    // The row sits above the box it addresses.
    const box = within(form).getByLabelText("Details");
    expect(
      to.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("puts the Details label right over its box, with the To row above it, and never folds the row", () => {
    // Every chip on a line of its own: a new card's row still shows each one.
    const top = vi
      .spyOn(HTMLElement.prototype, "offsetTop", "get")
      .mockImplementation(function (this: HTMLElement) {
        return this.dataset.recipient === "reviewer" ? 60 : 0;
      });
    const height = vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockReturnValue(44);
    try {
      const { form } = open(desk().client);
      const to = within(form).getByRole("group", { name: "To" });
      const label = within(form).getByText("Details", { selector: "label" });
      const head = label.closest("[data-composer-head]") as HTMLElement;
      // The "To" row, then the label's line, then the box.
      expect(head.previousElementSibling).toBe(to);
      const box = within(form).getByLabelText("Details");
      expect(
        head.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
      // Nothing between the label's line and the box but the empty alerts.
      const between: Element[] = [];
      for (
        let el = head.nextElementSibling;
        el !== null && !el.contains(box);
        el = el.nextElementSibling
      )
        between.push(el);
      expect(between.every((el) => el.textContent === "")).toBe(true);
      // The chips wrap inside their own list beside "To", so a second line
      // starts under the first chip; and they stay chips.
      const chipList = to.querySelector("[data-recipient]")
        ?.parentElement as HTMLElement;
      expect(chipList.parentElement).toBe(to);
      expect(chipList.className).toContain("flex-wrap");
      expect(to.className).not.toContain("flex-wrap");
      expect(within(form).queryByTestId("composer-to-folded")).toBeNull();
      expect(
        [...to.querySelectorAll("[data-recipient]")].map((c) =>
          c.getAttribute("data-recipient"),
        ),
      ).toEqual(DEFAULT_TO);
    } finally {
      top.mockRestore();
      height.mockRestore();
    }
  });

  it("holds Create back while it goes to no one, and says to pick someone", async () => {
    const d = desk();
    const { form } = open(d.client);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    const create = within(form).getByRole("button", { name: "Create card" });
    expect(create.hasAttribute("aria-disabled")).toBe(false);
    for (const name of DEFAULT_TO) {
      fireEvent.click(
        within(form).getByRole("button", { name: `Remove ${name}` }),
      );
    }
    expect(create.hasAttribute("aria-disabled")).toBe(true);
    expect(within(form).getByTestId("composer-to-none").textContent).toBe(
      "Pick who gets this, or type @ to pick a name.",
    );
    fireEvent.keyDown(within(form).getByLabelText("Details"), {
      key: "Enter",
      ctrlKey: true,
    });
    expect(d.calls("hylla_card_create")).toEqual([]);

    // Add puts one back, from the names offered, and only that one.
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const menu = await screen.findByRole("menu");
    const offered = within(menu).getAllByRole("menuitemcheckbox");
    expect(offered.map((o) => o.textContent)).toEqual(DEFAULT_TO);
    expect(offered.map((o) => o.getAttribute("aria-checked"))).toEqual([
      "false",
      "false",
    ]);
    fireEvent.click(
      within(menu).getByRole("menuitemcheckbox", { name: "reviewer" }),
    );
    fireEvent.click(create);
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        { request: expect.objectContaining({ to: ["reviewer"] }) },
      ]),
    );
  });

  it("saves a draft for no one into the board's first private column, while Create still waits for a pick (DL-738 item 4)", async () => {
    const d = desk();
    const { form, onCreated } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    const save = within(form).getByRole("button", { name: "Save draft" });
    // A draft needs a title, as any card does.
    expect(save.hasAttribute("aria-disabled")).toBe(true);
    fireEvent.click(save);
    expect(d.calls("hylla_card_create")).toEqual([]);
    // Spaces are no title.
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "   " },
    });
    expect(save.hasAttribute("aria-disabled")).toBe(true);
    expect(
      within(form)
        .getByRole("button", { name: "Create card" })
        .hasAttribute("aria-disabled"),
    ).toBe(true);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "An idea" },
    });
    fireEvent.change(within(form).getByLabelText("Details"), {
      target: { value: "first words" },
    });
    for (const name of DEFAULT_TO) {
      fireEvent.click(
        within(form).getByRole("button", { name: `Remove ${name}` }),
      );
    }
    const create = within(form).getByRole("button", { name: "Create card" });
    expect(create.hasAttribute("aria-disabled")).toBe(true);
    expect(save.hasAttribute("aria-disabled")).toBe(false);
    // Said under the buttons, so the person knows where it goes.
    expect(save.getAttribute("aria-describedby")).toBeTruthy();
    expect(
      document.getElementById(save.getAttribute("aria-describedby") ?? "")
        ?.textContent,
    ).toBe("Save draft keeps it in Drafts, for you alone, until you send it.");
    fireEvent.click(save);
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: {
            key: expect.stringMatching(/^[0-9a-f-]{36}$/),
            title: "An idea",
            body: "first words",
            column: "drafts",
            to: [],
          },
        },
      ]),
    );
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        "An idea",
        "hylla.work@main/card/new",
      ),
    );
  });

  it("keeps whoever was picked on a saved draft, whatever column is chosen", async () => {
    const d = desk();
    const { form } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Later" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Save draft" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: expect.objectContaining({
            column: "drafts",
            to: DEFAULT_TO,
          }),
        },
      ]),
    );
  });

  it("saves one draft however fast Save draft and Create are pressed while it is on its way", async () => {
    let answer: (v: unknown) => void = () => undefined;
    const d = desk(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const { form, onCreated } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Quick" },
    });
    const save = within(form).getByRole("button", { name: "Save draft" });
    fireEvent.click(save);
    fireEvent.click(save);
    fireEvent.click(
      within(form).getByRole("button", { name: /Create card|Creating…/ }),
    );
    await waitFor(() => expect(d.calls("hylla_card_create")).toHaveLength(1));
    answer({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
    });
    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
    expect(d.calls("hylla_card_create")).toHaveLength(1);
  });

  it("makes one card when Create and Save draft are pressed again before the form is drawn again", async () => {
    let answer: (v: unknown) => void = () => undefined;
    const d = desk(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    const { form, onCreated } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Twice" },
    });
    const create = within(form).getByRole("button", { name: "Create card" });
    const save = within(form).getByRole("button", { name: "Save draft" });
    // All three land before the render that marks the form busy.
    act(() => {
      create.click();
      save.click();
      create.click();
    });
    await waitFor(() => expect(d.calls("hylla_card_create")).toHaveLength(1));
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(d.calls("hylla_card_create")).toHaveLength(1);
    answer({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
    });
    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
  });

  it("refuses a Save draft pressed with no title, though the press lands", async () => {
    const d = desk();
    const { form } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    const save = within(form).getByRole("button", { name: "Save draft" });
    for (const title of ["", "   "]) {
      fireEvent.change(within(form).getByLabelText("Title"), {
        target: { value: title },
      });
      fireEvent.click(save);
    }
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(d.calls("hylla_card_create")).toEqual([]);
  });

  it("holds Create back on a board that declares no columns", async () => {
    const d = desk();
    const { form } = open(d.client, DEFAULT_TO, {}, []);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Nowhere to go" },
    });
    const create = within(form).getByRole("button", { name: "Create card" });
    expect(create.hasAttribute("aria-disabled")).toBe(true);
    fireEvent.click(create);
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(d.calls("hylla_card_create")).toEqual([]);
  });

  it("locks the form while the card is on its way, and clears the last refusal as it goes", async () => {
    let calls = 0;
    let answer: (v: unknown) => void = () => undefined;
    const d = desk(() => {
      calls += 1;
      if (calls === 1) throw { error: "The board is busy. Try again." };
      return new Promise((resolve) => {
        answer = resolve;
      });
    });
    const { form, onCreated } = open(d.client);
    const title = within(form).getByLabelText("Title") as HTMLInputElement;
    fireEvent.change(title, { target: { value: "Plan" } });
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    expect((await within(form).findByRole("alert")).textContent).toContain(
      "The board is busy. Try again.",
    );
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() => expect(d.calls("hylla_card_create")).toHaveLength(2));
    // On its way: the old refusal is gone, and nothing can be changed.
    expect(within(form).queryByRole("alert")).toBe(null);
    expect(title.disabled).toBe(true);
    expect(
      within(form).getByRole("button", { name: "Creating…" }),
    ).toBeTruthy();
    answer({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
    });
    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
  });

  it("takes a refusal away when it is dismissed, keeping what was typed", async () => {
    const d = desk(() => {
      throw { error: "That column is not on this board. Pick another." };
    });
    const { form } = open(d.client);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await within(form).findByRole("alert");
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    await waitFor(() => expect(within(form).queryByRole("alert")).toBe(null));
    expect(
      (within(form).getByLabelText("Title") as HTMLInputElement).value,
    ).toBe("Plan");
  });

  it("offers no Save draft where the board has no private column", () => {
    const { form } = open(desk().client);
    expect(within(form).queryByRole("button", { name: "Save draft" })).toBe(
      null,
    );
  });

  it("offers every session the board knows, once each by its current name, with only the defaults picked (DL-619)", async () => {
    const d = desk();
    const { form } = open(d.client, ["orchestrator", "reviewer"], {
      participants: ["lead", "planner", "valv", "developer"],
      aliases: { orchestrator: "lead" },
    });
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    expect(
      [
        ...within(form)
          .getByRole("group", { name: "To" })
          .querySelectorAll("[data-recipient]"),
      ].map((c) => c.getAttribute("data-recipient")),
    ).toEqual(["lead", "reviewer"]);
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const menu = await screen.findByRole("menu");
    const offered = within(menu).getAllByRole("menuitemcheckbox");
    expect(offered.map((o) => o.textContent)).toEqual([
      "lead",
      "reviewer",
      "planner",
      "valv",
    ]);
    expect(offered.map((o) => o.getAttribute("aria-checked"))).toEqual([
      "true",
      "true",
      "false",
      "false",
    ]);
    fireEvent.click(
      within(menu).getByRole("menuitemcheckbox", { name: "planner" }),
    );
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: expect.objectContaining({
            to: ["lead", "reviewer", "planner"],
          }),
        },
      ]),
    );
  });

  // Taking a session off the list is proven through the whole board, where
  // the sessions come from: `KanbanPage.test.tsx`.
  it("offers no removal where no board lists sessions", async () => {
    const d = desk();
    const { form } = open(d.client, ["lead"], {
      participants: ["lead", "planner"],
    });
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    const menu = await screen.findByRole("menu");
    expect(within(menu).queryAllByRole("menuitem")).toEqual([]);
  });

  it("never wakes Create for a typed @name: nothing is read out of the text (DL-681 item 2)", () => {
    const d = desk();
    const { form } = open(d.client);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    for (const name of DEFAULT_TO) {
      fireEvent.click(
        within(form).getByRole("button", { name: `Remove ${name}` }),
      );
    }
    const create = within(form).getByRole("button", { name: "Create card" });
    fireEvent.change(within(form).getByLabelText("Details"), {
      target: { value: "@planner can you take this?" },
    });
    expect(create.hasAttribute("aria-disabled")).toBe(true);
    fireEvent.click(create);
    expect(d.calls("hylla_card_create")).toEqual([]);
  });

  it("picks with @ in Details: the name joins To and goes with the card as a mention its own recipients may hold (DL-681 items 1 and 5)", async () => {
    const d = desk();
    const { form } = open(d.client, ["lead"], {
      participants: ["lead", "planner"],
    });
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    const details = within(form).getByLabelText(
      "Details",
    ) as HTMLTextAreaElement;
    details.focus();
    for (const ch of "Ask @pl") {
      fireEvent.change(details, { target: { value: details.value + ch } });
    }
    expect(
      within(screen.getByRole("listbox", { name: "Who to mention" }))
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["planner"]);
    fireEvent.keyDown(details, { key: "Enter" });
    // The box shows the name; the card's text keeps the link it stands for.
    expect(details.value).toBe("Ask @planner ");
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: expect.objectContaining({
            body: "Ask [@planner](./ref/r1) ",
            to: ["lead", "planner"],
            links: [{ key: "r1", target: { kind: "person", name: "planner" } }],
          }),
        },
      ]),
    );
  });

  // Back is the board header's arrow, above the panel (DL-557 item 3): the
  // panel draws no labelled Back of its own; Escape still leaves it.
  it("goes back to the board on Escape, and draws no Back button of its own", () => {
    const { onClose } = open(desk().client);
    expect(screen.queryByRole("button", { name: /back/i })).toBeNull();
    fireEvent.keyDown(screen.getByLabelText("Title"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

// Save draft lives in the panel, outside the box's own hold, so nothing but the
// box telling the panel can stop a draft going without the person's picture.
describe("a kept picture waiting on a new card", () => {
  const PNG = Uint8Array.from([
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1,
  ]);

  /** The panel on an iPad, its pen pressed and the picture on its way back. */
  async function withPicture(read: Answer) {
    onAnIpad();
    const d = desk(
      undefined,
      keptInkAnswers({ pictures: [freshInkPath("waiting")], read }),
    );
    const { form } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "An idea" },
    });
    await writeByHand(form);
    await waitFor(() => expect(d.calls(INK_READ)).toHaveLength(1));
    const save = within(form).getByRole("button", { name: "Save draft" });
    return { d, form, save };
  }

  it("holds Save draft for the reason Send gives, until the person drops the picture", async () => {
    const { d, form, save } = await withPicture(() => {
      throw { code: "inkGone", message: "The kept picture is gone." };
    });
    await within(form).findByRole("alert");
    expect(save.hasAttribute("aria-disabled")).toBe(true);
    expect(within(form).getByTestId("composer-held").textContent).toBe(
      PICTURE_HOLDS_SEND,
    );
    fireEvent.click(save);
    // A send that starts holds the title in the same press, before any answer.
    expect(
      (within(form).getByLabelText("Title") as HTMLInputElement).disabled,
    ).toBe(false);
    await act(async () => {});
    expect(d.calls("hylla_card_create")).toEqual([]);

    fireEvent.click(
      within(form).getByRole("button", { name: "Drop the picture" }),
    );
    expect(save.hasAttribute("aria-disabled")).toBe(false);
    fireEvent.click(save);
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: expect.objectContaining({
            column: "drafts",
            title: "An idea",
          }),
        },
      ]),
    );
  });

  it("holds Save draft while the picture saves, then saves the draft with it", async () => {
    let answer: (bytes: ArrayBuffer) => void = () => {};
    const { d, save } = await withPicture(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    expect(save.hasAttribute("aria-disabled")).toBe(true);
    fireEvent.click(save);
    await act(async () => {});
    expect(d.calls("hylla_card_create")).toEqual([]);

    await act(async () => {
      answer(PNG.slice().buffer);
    });
    await waitFor(() => expect(save.hasAttribute("aria-disabled")).toBe(false));
    fireEvent.click(save);
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        {
          request: expect.objectContaining({
            column: "drafts",
            attachments: [
              expect.stringMatching(
                /^\/work\/hylla\/\.hylla\/attachments\/Handwriting .*\.png$/,
              ),
            ],
          }),
        },
      ]),
    );
  });
});

// The iPad's copy goes only once a card that carries the picture is saved:
// until then the desktop's copy may still be swept as unsent, and the iPad's
// is the one sure to last.
describe("the iPad's copy of a picture on a new card", () => {
  afterEach(() => {
    useLeftInk.setState({ left: [] });
  });

  const FILES = "kanban-new-card-files";
  const CARD_MADE = {
    node_id: "hylla.work@main/card/new",
    card_id: "hylla.work@main/card/new",
    attached: 1,
  };

  /** The panel on an iPad with one picture attached, past every check. */
  async function withAttached(picture: {
    create?: Answer;
    discard?: Answer;
    pictures?: readonly string[];
    read?: Answer;
    order?: string[];
  }) {
    const inkPath = picture.pictures?.[0] ?? freshInkPath("new-card");
    onAnIpad();
    const d = desk(
      picture.create,
      keptInkAnswers({
        pictures: picture.pictures ?? [inkPath],
        read: picture.read,
        discard: picture.discard,
        order: picture.order,
      }),
    );
    const { form, onCreated } = open(d.client, DEFAULT_TO, {}, WITH_DRAFTS);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "An idea" },
    });
    await writeByHand(form);
    const remove = await attachedPicture(form, FILES);
    const save = within(form).getByRole("button", { name: "Save draft" });
    await waitFor(() => expect(save.hasAttribute("aria-disabled")).toBe(false));
    const create = within(form).getByRole("button", { name: "Create card" });
    return { d, form, save, create, remove, onCreated, inkPath };
  }

  /** A create that answers only when the test lets it, noting when it did. */
  function heldCreate(order: string[]) {
    const made = later();
    const create: Answer = async () => {
      await made.promise;
      order.push("card saved");
      return CARD_MADE;
    };
    return { create, land: () => made.resolve() };
  }

  const sentPaths = (d: ReturnType<typeof desk>, at = 0): string[] =>
    (
      d.calls("hylla_card_create")[at] as {
        request: { attachments?: string[] };
      }
    ).request.attachments ?? [];

  // One per way the panel sends, so a send route that forgets the landing
  // is caught: Save draft never passes through the box's own Send.
  it.each([
    { how: "Create card", press: "create" as const },
    { how: "Save draft", press: "save" as const },
  ])("$how: the iPad's copy goes only after the card carrying it is saved", async ({
    press,
  }) => {
    const order: string[] = [];
    const held = heldCreate(order);
    const p = await withAttached({ create: held.create, order });
    fireEvent.click(p[press]);
    await waitFor(() => expect(p.d.calls("hylla_card_create")).toHaveLength(1));
    expect(sentPaths(p.d)).toEqual([
      expect.stringMatching(/\/\.hylla\/attachments\/Handwriting .*\.png$/),
    ]);
    await longEnoughToHash();
    // Sent is not saved: nothing may go before the card is.
    expect(order).toEqual([]);
    await act(async () => held.land());
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(order).toEqual(["card saved", `discard ${p.inkPath}`]),
    );
    expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]);
  });

  // The card is saved before the host hears of it, so a host that throws must
  // not leave a landed picture's iPad copy behind for ever.
  it("a host that throws once the card is saved still lets the iPad's copy go", async () => {
    const p = await withAttached({ create: async () => CARD_MADE });
    p.onCreated.mockImplementation(() => {
      throw new Error("the host broke after the card was saved");
    });
    fireEvent.click(p.create);
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    // The panel's own catch holds the throw: it shows, it is not unhandled.
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain(
      "the host broke after the card was saved",
    );
    expect(p.d.calls("hylla_card_create")).toHaveLength(1);
    expect(sentPaths(p.d)).toEqual([
      expect.stringMatching(/\/\.hylla\/attachments\/Handwriting .*\.png$/),
    ]);
    await waitFor(() =>
      expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]),
    );
  });

  // Route C: the desktop swept its copy while the box stayed open, so the
  // send is refused; the iPad's copy is then the only one left.
  it("a card refused because its picture's file is gone keeps the iPad's copy", async () => {
    const p = await withAttached({
      create: () => {
        throw {
          error: "Hylla will not attach this file: no file exists there.",
          detail: "The attachment is not on the disk.",
        };
      },
    });
    fireEvent.click(p.save);
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain("Card not saved");
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });

  // Route B: no answer, or a refusal as already saved, proves nothing about
  // which files a landed card carries, so neither lets the copy go.
  it.each([
    {
      how: "the send timed out",
      fail: (): never => {
        throw new HyllaClientError(
          "tauri",
          "invoke hylla_card_create timed out after 60000ms",
          { timeoutMs: 60_000 },
        );
      },
      title: "No reply yet",
    },
    {
      how: "the link dropped after the send left",
      fail: (): never => {
        throw new RemoteError("disconnected", "reply lost after commit");
      },
      title: "No reply yet",
    },
    {
      how: "the desktop says it was already saved",
      fail: (): never => {
        throw {
          error:
            "This was already saved. Check the board before sending it again.",
        };
      },
      title: "Card not saved",
    },
  ])("when $how, the iPad's copy stays", async ({ fail, title }) => {
    const p = await withAttached({ create: fail });
    fireEvent.click(p.save);
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain(title);
    expect(p.onCreated).not.toHaveBeenCalled();
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });

  // The same key sent again and saved is the landing the first try never had.
  it("a send with no reply keeps the copy; sent again and saved, it goes", async () => {
    let tries = 0;
    const p = await withAttached({
      create: () => {
        tries += 1;
        if (tries === 1) {
          throw new HyllaClientError(
            "tauri",
            "invoke hylla_card_create timed out after 60000ms",
            { timeoutMs: 60_000 },
          );
        }
        return CARD_MADE;
      },
    });
    fireEvent.click(p.save);
    await within(p.form).findByRole("alert");
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
    fireEvent.click(p.save);
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    const keys = p.d
      .calls("hylla_card_create")
      .map((c) => (c.request as { key: string }).key);
    expect(keys).toHaveLength(2);
    expect(keys[0]).toBe(keys[1]);
    expect(sentPaths(p.d, 1)).toHaveLength(1);
    await waitFor(() =>
      expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]),
    );
  });

  // A file taken off is not in what lands, so its copy has not gone anywhere.
  it("a picture taken off before the card is saved stays on the iPad", async () => {
    const p = await withAttached({});
    fireEvent.click(p.remove);
    expect(within(p.form).queryByTestId(FILES)).toBeNull();
    fireEvent.click(p.save);
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    expect(sentPaths(p.d)).toEqual([]);
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });

  // What lands decides, path by path, never "every picture this box held".
  it("of two pictures, only the one the saved card carries leaves the iPad", async () => {
    const first = freshInkPath("first");
    const second = freshInkPath("second");
    // Two pictures are two files: the desktop takes bytes that begin a file
    // already saved for this send as that file again.
    const secondPng = Uint8Array.from([...KEPT_PNG.slice(0, 8), 9, 8, 7]);
    const p = await withAttached({
      pictures: [first, second],
      read: ({ path }) =>
        (path === second ? secondPng : KEPT_PNG).slice().buffer,
    });
    await writeByHand(p.form);
    await waitFor(() =>
      expect(
        within(within(p.form).getByTestId(FILES)).getAllByRole("button", {
          name: /^Do not send Handwriting /,
        }),
      ).toHaveLength(2),
    );
    expect(p.d.calls(INK_READ)).toEqual([{ path: first }, { path: second }]);
    fireEvent.click(p.remove);
    fireEvent.click(p.save);
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    expect(sentPaths(p.d)).toHaveLength(1);
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([{ path: second }]);
  });

  // By then the card is made, so the delete can neither hold it up nor read
  // as the card having failed.
  it("a refused delete after the card is saved says so once, and the card is made", async () => {
    const order: string[] = [];
    const held = heldCreate(order);
    const p = await withAttached({
      create: held.create,
      order,
      discard: () => {
        throw {
          code: "inkNotRemoved",
          message: "Hylla could not remove the kept picture: busy",
        };
      },
    });
    fireEvent.click(p.save);
    await waitFor(() => expect(p.d.calls("hylla_card_create")).toHaveLength(1));
    await longEnoughToHash();
    expect(useLeftInk.getState().left).toEqual([]);
    await act(async () => held.land());
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(useLeftInk.getState().left.map((l) => l.says)).toEqual([
        expect.stringContaining("could not remove the kept picture: busy"),
      ]),
    );
    expect(order).toEqual(["card saved", `discard ${p.inkPath}`]);
    expect(within(p.form).queryByRole("alert")).toBeNull();
  });

  it("a delete that never answers after the card is saved holds nothing up", async () => {
    const order: string[] = [];
    const held = heldCreate(order);
    const p = await withAttached({
      create: held.create,
      order,
      discard: () => new Promise(() => {}),
    });
    fireEvent.click(p.create);
    await waitFor(() => expect(p.d.calls("hylla_card_create")).toHaveLength(1));
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
    await act(async () => held.land());
    await waitFor(() => expect(p.onCreated).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(p.d.calls(INK_DISCARD)).toHaveLength(1));
    expect(order).toEqual(["card saved", `discard ${p.inkPath}`]);
  });
});
