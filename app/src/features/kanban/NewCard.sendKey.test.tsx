// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanColumn, LinkCandidates, LinkRequest } from "@/lib/hylla";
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
import type { SendContent, SendKeys } from "./sendKeys";

// The panel, its file picker and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

// The real hook, with what the panel hands it kept. No person can make the same
// text hold another target in one panel, so only this sees the links reach the
// compare.
const handed = vi.hoisted(() => [] as SendContent[]);
vi.mock("./sendKeys", async (real) => {
  const keys = await real<typeof import("./sendKeys")>();
  return {
    ...keys,
    useSendKeys: (first?: string): SendKeys => {
      const held = keys.useSendKeys(first);
      return {
        ...held,
        send: (content, call) => {
          handed.push(content);
          return held.send(content, call);
        },
      };
    },
  };
});

/**
 * A new card's send key names one card as sent: its title, Details, people,
 * files, links and column. A send that got no reply may have been saved, so a
 * changed card needs a new key or the desktop refuses it as saved already. The
 * same card keeps its key, so it is never made twice, and a refusal for that
 * card means it was made.
 */

beforeEach(() => {
  handed.length = 0;
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
  // jsdom lays out nothing; Radix and cmdk scroll their chosen row into view.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
  // cmdk sizes its list by one; jsdom has none.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  useWorkingFolder.getState().set(null);
});

const COLUMNS: KanbanColumn[] = [
  { name: "done", label: "Done", position: 30 },
  { name: "todo", label: "To do", position: 10 },
];
const WITH_DRAFTS: KanbanColumn[] = [
  ...COLUMNS,
  { name: "drafts", label: "Drafts", position: 40, private: true },
];
const DEFAULT_TO = ["lead", "reviewer"];
const FOLDER = "/work/hylla/.hylla/attachments";
const TARGET = "hylla.work@main/card/target";
const OTHER = "hylla.work@main/card/other";
const ELSEWHERE = "hylla.work@main/card/from-another-send";
const SAVED_WORDS =
  "This was already saved. Check the board before sending it again.";

const TITLE = "Plan";
const FIRST = "First words.";
const SECOND = "Other words.";
const NO_REPLY = "No reply yet";

/** One new card as the desktop receives it. */
interface SentCard {
  key: string;
  title: string;
  body: string;
  column: string;
  to: string[];
  attachments?: string[];
  links?: LinkRequest[];
}

const cardOf = (key: string): string => `hylla.work@main/card/${key}`;

/**
 * The desktop's create command as `card_create` behaves: a key seen before is
 * refused with the card it made. The first `lostReplies` cards it makes lose
 * their reply, as a link dropped after the commit does. With `heldFirst`, the
 * first key sent already holds a card from another send.
 */
function createDesk({
  lostReplies = 1,
  heldFirst = false,
  more = {},
}: {
  lostReplies?: number;
  heldFirst?: boolean;
  more?: Record<string, Answer>;
} = {}) {
  const saved: SentCard[] = [];
  const nodes = new Map<string, string>();
  const files = new FakeAttachments("/work/hylla", true);
  let calls = 0;
  const d = desktop({
    hylla_card_create: ({ request }) => {
      const r = request as SentCard;
      calls += 1;
      if (heldFirst && calls === 1) nodes.set(r.key, ELSEWHERE);
      const held = nodes.get(r.key);
      if (held !== undefined) {
        throw { error: SAVED_WORDS, already_saved: true, node_id: held };
      }
      const id = cardOf(r.key);
      nodes.set(r.key, id);
      saved.push(r);
      if (calls <= lostReplies) {
        throw new RemoteError("disconnected", "reply lost after commit");
      }
      return {
        node_id: id,
        card_id: id,
        attached: r.attachments?.length ?? 0,
      };
    },
    ...more,
  });
  answerAttachments(files);
  const sent = () =>
    d.calls("hylla_card_create").map((c) => c.request as SentCard);
  return {
    client: d.client,
    files,
    saved,
    sent,
    keys: () => sent().map((s) => s.key),
  };
}

type CreateDesk = ReturnType<typeof createDesk>;

function open(d: CreateDesk, columns: KanbanColumn[] = COLUMNS) {
  const onCreated = vi.fn();
  render(
    <NewCardPanel
      client={d.client}
      columns={columns}
      person="developer"
      recipientsDefault={DEFAULT_TO}
      onClose={vi.fn()}
      onCreated={onCreated}
    />,
  );
  return { form: screen.getByTestId("kanban-new-card-form"), onCreated };
}

function titleOf(form: HTMLElement): HTMLInputElement {
  return within(form).getByLabelText("Title") as HTMLInputElement;
}

function detailsOf(form: HTMLElement): HTMLTextAreaElement {
  return within(form).getByLabelText("Details") as HTMLTextAreaElement;
}

function write(form: HTMLElement, title: string, details: string): void {
  fireEvent.change(titleOf(form), { target: { value: title } });
  fireEvent.change(detailsOf(form), { target: { value: details } });
}

/** Presses `name` and waits for that send to end. */
async function press(
  form: HTMLElement,
  d: CreateDesk,
  name: "Create card" | "Save draft" = "Create card",
): Promise<void> {
  const before = d.sent().length;
  fireEvent.click(within(form).getByRole("button", { name }));
  await waitFor(() => expect(d.sent()).toHaveLength(before + 1));
  await within(form).findByRole("button", { name: "Create card" });
}

/** Sends the card as written, and waits to be told no reply came. */
async function createUnanswered(
  form: HTMLElement,
  d: CreateDesk,
): Promise<void> {
  await press(form, d);
  await within(form).findByText(NO_REPLY);
}

function alerts(form: HTMLElement): (string | null)[] {
  return within(form)
    .queryAllByRole("alert")
    .map((a) => a.textContent);
}

/** Adds one file with the composer's "+", waiting until it is on the list. */
async function addFile(form: HTMLElement, name: string): Promise<void> {
  const group = within(form).getByTestId("add-files");
  await within(group).findByText(/Saves to/);
  const input = within(group).getByTestId(
    "add-files-input",
  ) as HTMLInputElement;
  Object.defineProperty(input, "files", {
    value: [new File(["png"], name, { type: "image/png" })],
    configurable: true,
  });
  fireEvent.change(input);
  await within(form).findByText(name);
}

/** Types `chars` at the box's end, one key at a time, as a person does. */
function typeInBox(box: HTMLTextAreaElement, chars: string): void {
  for (const ch of chars) {
    const next = box.value + ch;
    fireEvent.change(box, {
      target: { value: next, selectionStart: next.length },
    });
  }
}

/** Types `[[`, asks for `title`, and picks the row offered with Return. */
async function link(
  form: HTMLElement,
  title: string,
  beforeQuery?: (input: HTMLInputElement) => Promise<void>,
): Promise<void> {
  const box = detailsOf(form);
  box.focus();
  typeInBox(box, "[[");
  const input = (await within(form).findByRole("combobox", {
    name: "Link to",
  })) as HTMLInputElement;
  await beforeQuery?.(input);
  fireEvent.change(input, { target: { value: title } });
  await waitFor(() =>
    expect(
      document.getElementById(input.getAttribute("aria-activedescendant") ?? "")
        ?.textContent,
    ).toContain(title),
  );
  await waitFor(() => {
    const list = document.getElementById(
      input.getAttribute("aria-controls") ?? "",
    );
    expect(list).not.toBeNull();
    expect(list?.getAttribute("aria-busy")).not.toBe("true");
  });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() =>
    expect(
      [...form.querySelectorAll("[data-link-shown]")].map((m) => m.textContent),
    ).toContain(title),
  );
}

describe("link helper readiness", () => {
  it("does not press Enter on an old matching option while the requested query is pending", async () => {
    let release!: (page: LinkCandidates) => void;
    const pending = new Promise<LinkCandidates>((resolve) => {
      release = resolve;
    });
    const page: LinkCandidates = {
      mode: "card",
      items: [{ kind: "card", id: TARGET, title: "Same", column: "todo" }],
      start: 0,
      total: 1,
    };
    const asked = vi.fn((args: Record<string, unknown>) => {
      const request = args.request as { query: string };
      return request.query === "" ? page : pending;
    });
    const d = createDesk({
      more: {
        hylla_link_candidates: asked,
        hylla_kanban_card: () => ({
          card: null,
          free_card: { archived: false },
        }),
      },
    });
    const { form } = open(d);
    const enters = vi.fn();
    form.addEventListener(
      "keydown",
      (event) => {
        if (event.key === "Enter") enters();
      },
      true,
    );
    const choosing = link(form, "Same", async (input) => {
      await waitFor(() =>
        expect(
          document.getElementById(
            input.getAttribute("aria-activedescendant") ?? "",
          )?.textContent,
        ).toContain("Same"),
      );
    });
    const failures: unknown[] = [];
    try {
      await waitFor(() => expect(asked).toHaveBeenCalledTimes(2));
      const input = within(form).getByRole("combobox", { name: "Link to" });
      await waitFor(() =>
        expect(
          document.getElementById(
            input.getAttribute("aria-activedescendant") ?? "",
          )?.textContent,
        ).toContain("Same"),
      );
      const list = document.getElementById(
        input.getAttribute("aria-controls") ?? "",
      );
      expect(list?.getAttribute("aria-busy")).toBe("true");
      expect(form.textContent).toContain("Searching…");
      console.log("delayed query before release", {
        enters: enters.mock.calls.length,
        busy: list?.getAttribute("aria-busy"),
      });
      expect(enters).not.toHaveBeenCalled();
      fireEvent.keyDown(input, { key: "Enter" });
      expect(form.querySelectorAll("[data-link-shown]")).toHaveLength(0);
      expect(list?.getAttribute("aria-busy")).toBe("true");
      expect(
        within(form)
          .getAllByRole("status")
          .some((status) => status.textContent?.includes("Searching…")),
      ).toBe(true);
    } catch (error) {
      failures.push(error);
    } finally {
      await act(async () => {
        release(page);
      });
      try {
        await choosing;
      } catch (error) {
        failures.push(error);
      }
    }
    if (failures.length > 0)
      throw new Error(
        `Delayed-query observation and helper completion: ${failures.map((error) => (error instanceof Error ? (error.stack ?? error.message) : String(error))).join("\n\n")}`,
      );
  });
});

describe.each([
  ["desktop", undefined],
  ["phone", "mobile"],
] as const)("a new card sent again after no reply (%s)", (_build, mode) => {
  beforeEach(() => {
    if (mode !== undefined) vi.stubEnv("MODE", mode);
  });

  // Wrong fix: a new key after every failure, which makes the same card twice.
  it("sends a changed card under a new key, and both are made", async () => {
    const d = createDesk();
    const { form, onCreated } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    fireEvent.change(detailsOf(form), { target: { value: SECOND } });
    await press(form, d);
    const [first, second] = d.keys();
    expect(second, "a changed card under the key already saved").not.toBe(
      first,
    );
    expect(d.saved.map((c) => c.body)).toEqual([FIRST, SECOND]);
    expect(alerts(form)).toEqual([]);
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(TITLE, cardOf(second), undefined),
    );
  });

  // Wrong fix: a new key whenever a send is tried again, which makes it twice.
  it("sends the same card under the same key, and treats the refusal as made", async () => {
    const d = createDesk();
    const { form, onCreated } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    await press(form, d);
    const [first, second] = d.keys();
    expect(second).toBe(first);
    expect(d.saved).toHaveLength(1);
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(TITLE, cardOf(first), undefined),
    );
    expect(alerts(form)).toEqual([]);
    // Made, the next new card starts empty.
    cleanup();
    const next = open(createDesk());
    expect(titleOf(next.form).value).toBe("");
    expect(detailsOf(next.form).value).toBe("");
  });
});

describe("the send key follows what the card holds", () => {
  // Wrong fix: only the last card and key are kept, so a return to the first
  // words takes a new key and makes the card twice.
  it("reuses the first key when the first words come back", async () => {
    const d = createDesk({ lostReplies: 2 });
    const { form } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    fireEvent.change(detailsOf(form), { target: { value: SECOND } });
    await createUnanswered(form, d);
    fireEvent.change(detailsOf(form), { target: { value: FIRST } });
    await press(form, d);
    const [first, second, third] = d.keys();
    expect(second, "a changed card under the key already saved").not.toBe(
      first,
    );
    expect(third, "the first card under a key of its own again").toBe(first);
    expect(d.saved.map((c) => c.body)).toEqual([FIRST, SECOND]);
    expect(alerts(form)).toEqual([]);
  });

  // Wrong fix: the Details compared alone, so a new title is refused away.
  it("takes a new key when only the title changes", async () => {
    const d = createDesk();
    const { form } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    fireEvent.change(titleOf(form), { target: { value: "Another plan" } });
    await press(form, d);
    const [first, second] = d.sent();
    expect(second.key).not.toBe(first.key);
    expect(d.saved.map((c) => c.title)).toEqual([TITLE, "Another plan"]);
  });

  // Wrong fix: the column left out, so the card stays where the first send put
  // it, and the person is told it moved.
  it("takes a new key when only the column changes", async () => {
    const d = createDesk();
    const { form } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    fireEvent.keyDown(screen.getByTestId("kanban-new-card-column"), {
      key: "ArrowDown",
    });
    await act(async () => {
      fireEvent.click(await screen.findByRole("option", { name: "Done" }));
    });
    await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
    await press(form, d);
    const [first, second] = d.sent();
    expect(second.column).toBe("done");
    expect(second.key).not.toBe(first.key);
    expect(d.saved.map((c) => c.column)).toEqual(["todo", "done"]);
  });

  // Save draft names its column as it sends, and the picked column stays.
  // Wrong fix: the picked column compared rather than the column sent.
  it("takes a new key when Save draft sends the same card to its own column", async () => {
    const d = createDesk();
    const { form } = open(d, WITH_DRAFTS);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    await press(form, d, "Save draft");
    const [first, second] = d.sent();
    expect(second.column).toBe("drafts");
    expect(second.key).not.toBe(first.key);
    expect(d.saved.map((c) => c.column)).toEqual(["todo", "drafts"]);
  });

  // Wrong fix: people left out, so the second person never gets the card.
  it("takes a new key when only who it goes to changes", async () => {
    const d = createDesk();
    const { form } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    fireEvent.click(
      within(form).getByRole("button", { name: "Remove reviewer" }),
    );
    await press(form, d);
    const [first, second] = d.sent();
    expect(second.to).toEqual(["lead"]);
    expect(second.key).not.toBe(first.key);
  });

  // Wrong fix: names compared in order, so the same people makes it twice.
  it("keeps the key when the same people are picked in another order", async () => {
    const d = createDesk();
    const { form, onCreated } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    fireEvent.click(within(form).getByRole("button", { name: "Remove lead" }));
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "lead",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await press(form, d);
    const [first, second] = d.sent();
    expect(second.to).toEqual(["reviewer", "lead"]);
    expect(second.key).toBe(first.key);
    expect(d.saved).toHaveLength(1);
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(
        TITLE,
        cardOf(first.key),
        undefined,
      ),
    );
    expect(alerts(form)).toEqual([]);
  });

  // Wrong fix: files left out, so the file is refused away with the card.
  it("takes a new key when only its files change", async () => {
    const d = createDesk();
    const { form } = open(d);
    write(form, TITLE, FIRST);
    await createUnanswered(form, d);
    await addFile(form, "shot.png");
    await press(form, d);
    const [first, second] = d.sent();
    expect(second.attachments).toEqual([`${FOLDER}/shot.png`]);
    expect(second.key).not.toBe(first.key);
  });

  // A pick takes a key no link in the box holds, so a second pick always moves
  // the text; the key alone cannot show the links reached the compare, so what
  // the panel hands the hook is read too. Wrong fix: the box's shown words
  // compared rather than the text sent, or the links left out.
  it("takes a new key when a second pick moves the text to a new link", async () => {
    let offered = TARGET;
    const candidates = (): LinkCandidates => ({
      mode: "card",
      items: [{ kind: "card", id: offered, title: "Same", column: "todo" }],
      start: 0,
      total: 1,
    });
    const d = createDesk({
      more: {
        hylla_link_candidates: candidates,
        hylla_kanban_card: () => ({
          card: null,
          free_card: { archived: false },
        }),
      },
    });
    const { form } = open(d);
    fireEvent.change(titleOf(form), { target: { value: TITLE } });
    await link(form, "Same");
    await createUnanswered(form, d);
    offered = OTHER;
    fireEvent.change(detailsOf(form), { target: { value: "" } });
    await link(form, "Same");
    await press(form, d);
    const [first, second] = d.sent();
    expect(second.links?.[0]?.target).toEqual({ kind: "card", id: OTHER });
    expect(second.key).not.toBe(first.key);
    expect(d.saved).toHaveLength(2);
    expect(handed[1]?.links).toEqual(second.links);
  });
});

describe("a refusal for a card this panel never sent under that key", () => {
  // Control. Wrong fix: every already_saved treated as made, so a card that was
  // never made closes the panel and its words go.
  it("keeps what was written and says so, and it is never lost by sending again", async () => {
    const d = createDesk({ heldFirst: true });
    const { form, onCreated } = open(d);
    write(form, TITLE, FIRST);
    await press(form, d);
    const [said] = alerts(form);
    expect(said).toContain("Card not saved");
    expect(said).toContain(SAVED_WORDS);
    expect(titleOf(form).value).toBe(TITLE);
    expect(detailsOf(form).value).toBe(FIRST);
    expect(onCreated).not.toHaveBeenCalled();
    // Pressed again the card is made, or its words stay in the panel.
    await press(form, d);
    expect(
      d.saved.some((c) => c.body === FIRST) || detailsOf(form).value === FIRST,
      "the words are neither on the board nor in the panel",
    ).toBe(true);
  });

  it("sends a changed card under a new key", async () => {
    const d = createDesk({ heldFirst: true, lostReplies: 0 });
    const { form, onCreated } = open(d);
    write(form, TITLE, FIRST);
    await press(form, d);
    fireEvent.change(detailsOf(form), { target: { value: SECOND } });
    await press(form, d);
    const [first, second] = d.keys();
    expect(second).not.toBe(first);
    expect(d.saved.map((c) => c.body)).toEqual([SECOND]);
    await waitFor(() =>
      expect(onCreated).toHaveBeenCalledWith(TITLE, cardOf(second), undefined),
    );
  });
});

describe("the key files are saved under", () => {
  // Control. Wrong fix: a key minted as the person types, which saves each file
  // under a key no send uses, so it is never settled.
  it("stays the same while the person types and adds files", async () => {
    const d = createDesk({ lostReplies: 0 });
    const { form } = open(d);
    write(form, TITLE, "Started");
    await addFile(form, "one.png");
    fireEvent.change(detailsOf(form), {
      target: { value: "Started, then went on" },
    });
    await addFile(form, "two.png");
    const sends = d.files.parts.map((p) => p.send);
    expect(sends).toHaveLength(2);
    expect(sends[1]).toBe(sends[0]);
    await press(form, d);
    expect(d.keys()).toEqual([sends[0]]);
  });
});
