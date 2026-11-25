// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanColumn } from "@/lib/hylla";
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
) {
  const d = desktop({ hylla_card_create: create });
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
  // Catches: an untouched To row sending its shown names, or an empty list,
  // as `to`, so the core takes the defaults as picked and never says which
  // it left out.
  it("is made in the first column with its title, Details and the files added in the composer, with no `to` while no one is picked", async () => {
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
            attachments: [`${FOLDER}/shot.png`],
          },
        },
      ]),
    );
    // No one picked: the core sends to the declared defaults itself.
    expect(d.calls("hylla_card_create")[0]).not.toHaveProperty("request.to");
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        "Fix the login",
        "hylla.work@main/card/new",
        undefined,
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

  // Catches: a row emptied on purpose sent as no one picked, which the core
  // would fill with the defaults.
  it("saves a draft for no one into the board's first private column, while Create still waits for a pick", async () => {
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
        undefined,
      ),
    );
  });

  // Catches: a draft no one picked for sent with no `to`, which the core
  // fills with no one in a column that is the person's alone.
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

  it("offers every session the board knows, once each by its current name, with only the defaults picked", async () => {
    const d = desk();
    const { form } = open(d.client, ["orchestrator", "reviewer"], {
      participants: ["lead", "reviewer", "planner", "valv", "developer"],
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

  it("never wakes Create for a typed @name: nothing is read out of the text", () => {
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

  it("picks with @ in Details: the name joins To and goes with the card as a mention its own recipients may hold", async () => {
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

  // Catches: a pick that ends as the defaults again read as no pick, so the
  // core would fill in whom the person took off and put back.
  it("sends exactly the names picked once the person changed the row, even back to the defaults", async () => {
    const d = desk();
    const { form } = open(d.client);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Plan" },
    });
    // Each default off and back, in the defaults' order: the row ends as
    // the defaults were, names and order alike.
    for (const name of DEFAULT_TO) {
      fireEvent.click(
        within(form).getByRole("button", { name: `Remove ${name}` }),
      );
      fireEvent.keyDown(
        within(form).getByRole("button", { name: "Add recipient" }),
        { key: "Enter" },
      );
      fireEvent.click(
        within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
          name,
        }),
      );
      fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    }
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_create")).toEqual([
        { request: expect.objectContaining({ to: DEFAULT_TO }) },
      ]),
    );
  });

  // Back is the board header's arrow, above the panel: the panel draws no
  // labelled Back of its own; Escape still leaves it.
  it("goes back to the board on Escape, and draws no Back button of its own", () => {
    const { onClose } = open(desk().client);
    expect(screen.queryByRole("button", { name: /back/i })).toBeNull();
    fireEvent.keyDown(screen.getByLabelText("Title"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("a new card whose names could not be checked", () => {
  // The core's note, as `hylla_work::NOT_READ_NOTE` says it.
  const NOT_READ =
    "Hylla could not check who holds these names now; the message is stored";

  it("hands what the core told to the board with the card made", async () => {
    const notHeld = { names: [], note: NOT_READ };
    const d = desk(() => ({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
      not_held: notHeld,
    }));
    const { form, onCreated } = open(d.client);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Ask the reviewer" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        "Ask the reviewer",
        "hylla.work@main/card/new",
        notHeld,
      ),
    );
  });
});

describe("a new card no one picked for, with a default that ran and ended", () => {
  // The core's note beside the defaults it left out, as
  // `hylla_work::SKIPPED_NOTE` says it.
  const SKIPPED = "skipped, not running now";

  // Catches: the untouched row sending the offered defaults as `to`, so the
  // core takes them as picked and never tells of the one it skipped; and the
  // screen dropping or rewording the core's note.
  it("shows only the default the board offers, sends no `to`, and hands on the core's note as worded", async () => {
    const notHeld = { names: ["gone"], note: SKIPPED };
    const d = desk(() => ({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
      not_held: notHeld,
    }));
    const { form, onCreated } = open(d.client, ["lead", "gone"], {
      participants: ["lead", "developer"],
    });
    expect(
      [
        ...within(form)
          .getByRole("group", { name: "To" })
          .querySelectorAll("[data-recipient]"),
      ].map((c) => c.getAttribute("data-recipient")),
    ).toEqual(["lead"]);
    fireEvent.change(within(form).getByLabelText("Title"), {
      target: { value: "Ask the lead" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Create card" }));
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        "Ask the lead",
        "hylla.work@main/card/new",
        notHeld,
      ),
    );
    expect(d.calls("hylla_card_create")).toEqual([
      {
        request: {
          key: expect.stringMatching(/^[0-9a-f-]{36}$/),
          title: "Ask the lead",
          body: "",
          column: "todo",
        },
      },
    ]);
    expect(d.calls("hylla_card_create")[0]).not.toHaveProperty("request.to");
  });
});
