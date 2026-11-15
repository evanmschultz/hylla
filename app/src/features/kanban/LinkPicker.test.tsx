// @vitest-environment jsdom

import type {
  LinkCandidates,
  LinkMode,
  LinkProbe,
  LinkRequest,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import axe from "axe-core";
import { type ReactElement, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "./Composer";
import { type Answer, desktop } from "./desktop.test-support";
import { LINK_PICKER_PAUSE_MS, linksInText, nextKey } from "./LinkPicker";

// The composer, the picker and Hylla's own client run for real; only the
// desktop answers, through Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  // cmdk keeps the chosen row in sight; jsdom draws nothing to scroll.
  Element.prototype.scrollIntoView = () => {};
  // cmdk sizes its list by one; jsdom lays nothing out, so none ever fires.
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
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

const FILE = "/work/hylla/app/src/attachment.rs";

/** One page in `mode` holding `items`, all of them. */
function pageOf(
  mode: LinkMode,
  items: LinkCandidates["items"],
  over: Partial<LinkCandidates> = {},
): LinkCandidates {
  return { mode, items, start: 0, total: items.length, ...over };
}

/** What the desktop offers in each mode (DL-687): one kind each. */
const PAGES: Record<LinkMode, LinkCandidates> = {
  file: pageOf(
    "file",
    [{ kind: "file", path: FILE, relative: "app/src/attachment.rs" }],
    { project: "/work/hylla" },
  ),
  card: pageOf("card", [
    {
      kind: "card",
      id: "card-2",
      title: "Attachments ride the board",
      column: "backlog",
    },
  ]),
  comment: pageOf("comment", [
    {
      kind: "comment",
      id: "comment-1",
      card_id: "card-2",
      entry: "comment",
      author: "planner",
      first_line: "A linked file is a pointer.",
    },
  ]),
};

/** The desktop's answer to a page asked for: the page of its mode. */
const PAGE: Answer = ({ request }) =>
  PAGES[(request as { mode: LinkMode }).mode];

const COMMITTED: LinkProbe = {
  file_name: "attachment.rs",
  place: "committed",
  lines: 600,
  commit: "abcdef1234567890abcdef1234567890abcdef12",
  branch: "main",
  branch_is_fallback: false,
  uncommitted_edits: true,
};

/** What the box and its draft links hold after each render. */
const seen: { text: string; links: LinkRequest[] } = { text: "", links: [] };

function Harness({
  client,
  initial,
}: {
  client: ReturnType<typeof desktop>["client"];
  initial: string;
}): ReactElement {
  const [text, setText] = useState(initial);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  seen.text = text;
  seen.links = links;
  return (
    <Composer
      client={client}
      testId="composer"
      label="Comment"
      text={text}
      setText={setText}
      files={[]}
      setFiles={() => {}}
      filesLabel="Files to send"
      filesTestId="composer-files"
      sending={false}
      sendable
      sendLabel="Send"
      onSend={() => {}}
      previewOf="your comment"
      previewUnder={3}
      maxLines={6}
      withoutFiles
      linking={{ links, setLinks, cardId: "card-1", cardTitle: "Card one" }}
    />
  );
}

/** A card read now, still on the board. */
const ON_BOARD: Answer = () => ({ card: null, free_card: { archived: false } });

function open({
  page = PAGE,
  probe = () => COMMITTED,
  card = ON_BOARD,
  initial = "See ",
}: {
  page?: LinkCandidates | Answer;
  probe?: Answer;
  card?: Answer;
  initial?: string;
} = {}) {
  const d = desktop({
    hylla_link_candidates: typeof page === "function" ? page : () => page,
    hylla_link_probe: probe,
    hylla_kanban_card: card,
  });
  render(<Harness client={d.client} initial={initial} />);
  const box = screen.getByRole("textbox", {
    name: "Comment",
  }) as HTMLTextAreaElement;
  return { d, box };
}

function last<T>(xs: readonly T[]): T | undefined {
  return xs[xs.length - 1];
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

/** Types `chars` into the picker's query, one key at a time. */
function typeInQuery(input: HTMLElement, chars: string): void {
  for (const ch of chars) {
    const el = input as HTMLInputElement;
    fireEvent.change(el, { target: { value: el.value + ch } });
  }
}

async function openPicker(box: HTMLTextAreaElement): Promise<HTMLElement> {
  box.focus();
  typeInBox(box, "[[");
  const input = await screen.findByRole("combobox", { name: "Link to" });
  await screen.findByRole("option", { name: /Attachments ride the board/ });
  return input;
}

describe("the [[ picker", () => {
  it("opens on the second [, keeps [[ in the box and takes focus into its combobox", async () => {
    const { box } = open();
    const input = await openPicker(box);
    expect(box.value).toBe("See [[");
    expect(document.activeElement).toBe(input);
    expect(box.getAttribute("aria-haspopup")).toBe("listbox");
    expect(box.hasAttribute("aria-expanded")).toBe(false);
    expect(box.hasAttribute("aria-controls")).toBe(false);
    expect(input.getAttribute("aria-expanded")).toBe("true");
    const list = document.getElementById(
      input.getAttribute("aria-controls") ?? "",
    );
    expect(list?.getAttribute("role")).toBe("listbox");
  });

  it("ArrowDown then Return in the query picks the second row, and focus goes back to the caret", async () => {
    const { box } = open();
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(seen.text).toBe("See [Attachments ride the board](./ref/r1)"),
    );
    expect(seen.links).toEqual([
      { key: "r1", target: { kind: "card", id: "card-2" } },
    ]);
    expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull();
    expect(document.activeElement).toBe(box);
    // The box shows the link as its words; the caret is after them.
    expect(box.value).toBe("See Attachments ride the board");
    expect(box.selectionStart).toBe(box.value.length);
  });

  it("selects the first match as the answer to a typed query lands, so Return picks it", async () => {
    const cards = pageOf("card", [
      { kind: "card", id: "card-9", title: "Ride along", column: "backlog" },
    ]);
    const { box } = open({
      page: (args) =>
        (args.request as { query: string }).query === "" ? PAGE(args) : cards,
    });
    const input = await openPicker(box);
    typeInQuery(input, "ride");
    await screen.findByRole("option", { name: /Ride along/ });
    await waitFor(() =>
      expect(
        document
          .getElementById(input.getAttribute("aria-activedescendant") ?? "")
          ?.textContent?.includes("Ride along"),
      ).toBe(true),
    );
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(seen.text).toBe("See [Ride along](./ref/r1)"));
  });

  it("Return before a typed query's list lands links nothing from the old list, and says it is searching", async () => {
    const cards = pageOf("card", [
      { kind: "card", id: "card-9", title: "Ride along", column: "backlog" },
    ]);
    let land = (): void => {};
    const { box } = open({
      page: (args) =>
        (args.request as { query: string }).query === ""
          ? PAGE(args)
          : new Promise((r) => {
              land = () => r(cards);
            }),
    });
    const input = await openPicker(box);
    typeInQuery(input, "ride");
    fireEvent.keyDown(input, { key: "Enter" });
    await act(async () => {
      // Long enough for a wrong pick to cross the IPC mock and the client.
      await new Promise((r) => setTimeout(r, 100));
    });
    expect(seen.text).toBe("See [[");
    expect(seen.links).toEqual([]);
    expect(screen.queryByRole("group", { name: /Lines of/ })).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("Searching…");
    expect(screen.getByRole("listbox").getAttribute("aria-busy")).toBe("true");
    await act(async () => land());
    await screen.findByRole("option", { name: /Ride along/ });
    expect(screen.getByRole("status").textContent).toBe("");
    expect(screen.getByRole("listbox").hasAttribute("aria-busy")).toBe(false);
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(seen.text).toBe("See [Ride along](./ref/r1)"));
  });

  it("names the selected row through aria-activedescendant, an option marked selected", async () => {
    const { box } = open();
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    await waitFor(() => {
      const row = document.getElementById(
        input.getAttribute("aria-activedescendant") ?? "",
      );
      expect(row?.getAttribute("role")).toBe("option");
      expect(row?.getAttribute("aria-selected")).toBe("true");
      expect(row?.textContent).toContain("Attachments ride the board");
    });
  });

  it("takes a typed Space into the query and asks again with it", async () => {
    const { box, d } = open();
    const input = await openPicker(box);
    typeInQuery(input, "ride ");
    expect((input as HTMLInputElement).value).toBe("ride ");
    await waitFor(() =>
      expect(
        d
          .calls("hylla_link_candidates")
          .map((c) => (c.request as { query: string }).query),
      ).toContain("ride "),
    );
    typeInQuery(input, "b");
    await waitFor(() =>
      expect(
        last(d.calls("hylla_link_candidates"))?.request as {
          card_id: string;
          query: string;
        },
      ).toMatchObject({ card_id: "card-1", query: "ride b" }),
    );
  });

  it("Esc keeps [[ and the query as text, focus at its end", async () => {
    const { box } = open();
    const input = await openPicker(box);
    typeInQuery(input, "attach");
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => expect(seen.text).toBe("See [[attach"));
    expect(document.activeElement).toBe(box);
    expect(box.selectionStart).toBe("See [[attach".length);
    expect(box.selectionEnd).toBe("See [[attach".length);
    expect(seen.links).toEqual([]);
  });

  it("Backspace on an empty query closes it and keeps [[", async () => {
    const { box } = open();
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "Backspace" });
    await waitFor(() =>
      expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull(),
    );
    expect(seen.text).toBe("See [[");
    expect(document.activeElement).toBe(box);
    expect(box.selectionStart).toBe(6);
  });

  it("the Close button closes it, keeping [[ and the query", async () => {
    const { box } = open();
    const input = await openPicker(box);
    typeInQuery(input, "x");
    fireEvent.click(
      screen.getByRole("button", { name: "Close, keep [[ as text" }),
    );
    await waitFor(() => expect(seen.text).toBe("See [[x"));
    expect(document.activeElement).toBe(box);
  });

  it("never opens for a [ typed while composing, nor for full-width ［［", async () => {
    const { box } = open();
    box.focus();
    fireEvent.compositionStart(box);
    typeInBox(box, "[[");
    fireEvent.compositionEnd(box);
    typeInBox(box, " ［［");
    await act(async () => {});
    expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull();
    expect(box.value).toBe("See [[ ［［");
  });

  it("says how many it shows of how many match", async () => {
    const many = pageOf(
      "card",
      Array.from({ length: 50 }, (_, i) => ({
        kind: "card" as const,
        id: `card-${i}`,
        title: `Card ${i}`,
        column: "backlog",
      })),
      { total: 812, next: 50 },
    );
    const { box } = open({ page: many });
    box.focus();
    typeInBox(box, "[[");
    expect(await screen.findByText("Showing 50 of 812")).toBeTruthy();
  });

  it("shows the next page on asking, after the ones shown", async () => {
    const card = (i: number) => ({
      kind: "card" as const,
      id: `card-${i}`,
      title: `Card ${i}`,
      column: "backlog",
    });
    const { box, d } = open({
      page: ({ request }) => {
        const start = (request as { cursor?: number }).cursor ?? 0;
        return pageOf(
          "card",
          Array.from({ length: 50 }, (_, i) => card(start + i)),
          { start, total: 120, next: start + 50 },
        );
      },
    });
    box.focus();
    typeInBox(box, "[[");
    await screen.findByText("Showing 50 of 120");
    fireEvent.click(screen.getByRole("button", { name: "Show 50 more" }));
    expect(await screen.findByText("Showing 100 of 120")).toBeTruthy();
    expect(
      last(d.calls("hylla_link_candidates"))?.request as { cursor: number },
    ).toMatchObject({ cursor: 50, query: "" });
    // A row's name runs its title into its column. Its text is its name: a
    // query by name weighs all hundred rows' names, which under load alone
    // outran the test's bound.
    const rows = screen.getAllByRole("option");
    expect(rows).toHaveLength(100);
    expect(rows[0].textContent).toBe("Card 0Backlog");
    expect(rows[99].textContent).toBe("Card 99Backlog");
  });

  it("never reuses a key the text still holds, though the links were lost", async () => {
    const { box } = open({ initial: "Kept [a](./ref/r1) " });
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(seen.text).toBe(
        "Kept [a](./ref/r1) [Attachments ride the board](./ref/r2)",
      ),
    );
    expect(nextKey([], "[a](./ref/r1) [b](./ref/r2)")).toBe("r3");
    expect(
      nextKey(
        [{ key: "r1", target: { kind: "card", id: "x" } }],
        "[b](./ref/r2)",
      ),
    ).toBe("r3");
  });

  it("puts a space before a link picked after the text was pasted over", async () => {
    const { box } = open();
    const input = await openPicker(box);
    fireEvent.change(box, {
      target: { value: "PASTED over all", selectionStart: 15 },
    });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(seen.text).toBe(
        "PASTED over all [Attachments ride the board](./ref/r1)",
      ),
    );
  });

  it("refuses a card archived while the list was open, says so, and takes it off the list", async () => {
    const { box } = open({
      card: () => ({ card: null, free_card: { archived: true } }),
    });
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    const said = await screen.findByRole("alert");
    expect(said.getAttribute("data-tone")).toBe("error");
    expect(said.textContent).toBe(
      "That card is no longer on the board. Pick another.",
    );
    expect(seen.links).toEqual([]);
    expect(seen.text).toBe("See [[");
    expect(
      screen.queryByRole("option", { name: /Attachments ride the board/ }),
    ).toBeNull();
    expect(screen.getByRole("combobox", { name: "Link to" })).toBeTruthy();
  });

  /** A card read the test answers when it chooses. */
  function heldCard(): { card: Answer; land: () => void } {
    let land = (): void => {};
    const card: Answer = () =>
      new Promise((r) => {
        land = () => r({ card: null, free_card: { archived: false } });
      });
    return { card, land: () => land() };
  }

  it("Return twice on a card while it is read links it once, and shows the row busy meanwhile", async () => {
    const held = heldCard();
    const { box, d } = open({ card: held.card });
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    const row = screen.getByRole("option", {
      name: /Attachments ride the board/,
    });
    await waitFor(() => expect(row.getAttribute("aria-busy")).toBe("true"));
    expect((await screen.findByRole("status")).textContent).toBe(
      "Checking Attachments ride the board is still on the board…",
    );
    fireEvent.keyDown(input, { key: "Enter" });
    expect(d.calls("hylla_kanban_card")).toHaveLength(1);
    await act(async () => held.land());
    await waitFor(() =>
      expect(seen.text).toBe("See [Attachments ride the board](./ref/r1)"),
    );
    expect(seen.links).toHaveLength(1);
  });

  it("Esc while a card is read links nothing, even once the read lands", async () => {
    const held = heldCard();
    const { box } = open({ card: held.card });
    const input = await openPicker(box);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull(),
    );
    await act(async () => {
      held.land();
      // Long enough for the answer to cross the IPC mock and the client.
      await new Promise((r) => setTimeout(r, 100));
    });
    expect(seen.text).toBe("See [[");
    expect(seen.links).toEqual([]);
  });

  it("puts the link's words in with one insert over the [[, so one Undo takes it out", async () => {
    const { box } = open();
    const input = await openPicker(box);
    const inserts: { text: string; from: number; to: number }[] = [];
    const exec = vi.fn((cmd: string, _ui: boolean, value?: string) => {
      if (cmd !== "insertText" || value === undefined) return false;
      const el = document.activeElement as HTMLTextAreaElement;
      inserts.push({
        text: value,
        from: el.selectionStart,
        to: el.selectionEnd,
      });
      el.setRangeText(value, el.selectionStart, el.selectionEnd, "end");
      el.dispatchEvent(new Event("input", { bubbles: true }));
      return true;
    });
    document.execCommand = exec as unknown as typeof document.execCommand;
    try {
      fireEvent.keyDown(input, { key: "ArrowDown" });
      fireEvent.keyDown(input, { key: "Enter" });
      await waitFor(() => expect(inserts).toHaveLength(1));
      expect(inserts[0]).toEqual({
        text: "Attachments ride the board",
        from: 4,
        to: 6,
      });
      await waitFor(() =>
        expect(seen.text).toBe("See [Attachments ride the board](./ref/r1)"),
      );
    } finally {
      // biome-ignore lint/suspicious/noExplicitAny: jsdom has no execCommand of its own.
      delete (document as any).execCommand;
    }
  });

  it("offers no person or agent in any mode: they are picked with @ (DL-687 item 1)", async () => {
    const { box, d } = open();
    await openPicker(box);
    for (const name of ["File", "Card", "Comment"]) {
      fireEvent.click(screen.getByRole("tab", { name }));
      await waitFor(() =>
        expect(
          screen.getByRole("tab", { name }).getAttribute("aria-selected"),
        ).toBe("true"),
      );
      expect(screen.queryByText(/People and agents/)).toBeNull();
    }
    const modes = d
      .calls("hylla_link_candidates")
      .map((c) => (c.request as { mode: LinkMode }).mode);
    expect(new Set(modes)).toEqual(new Set(["card", "file"]));
  });

  it("shows one mode at a time, Card first, from a tab row a keyboard reaches (DL-687 item 2)", async () => {
    const { box, d } = open();
    await openPicker(box);
    const tabs = screen.getByRole("tablist", { name: "Link to what" });
    const named = screen
      .getAllByRole("tab")
      .map((t) => [t.textContent, t.getAttribute("aria-selected")]);
    expect(named).toEqual([
      ["File", "false"],
      ["Card", "true"],
      ["Comment", "false"],
    ]);
    // One tab stop: the chosen tab; the arrow keys move between them.
    const card = screen.getByRole("tab", { name: "Card" });
    expect(card.tabIndex).toBe(0);
    expect(screen.getByRole("tab", { name: "File" }).tabIndex).toBe(-1);
    card.focus();
    fireEvent.keyDown(tabs, { key: "ArrowLeft" });
    const file = screen.getByRole("tab", { name: "File" });
    await waitFor(() =>
      expect(file.getAttribute("aria-selected")).toBe("true"),
    );
    expect(document.activeElement).toBe(file);
    expect(
      await screen.findByRole("option", { name: /attachment\.rs/ }),
    ).toBeTruthy();
    expect(
      screen.queryByRole("option", { name: /Attachments ride/ }),
    ).toBeNull();
    fireEvent.keyDown(tabs, { key: "End" });
    expect(
      screen
        .getByRole("tab", { name: "Comment" })
        .getAttribute("aria-selected"),
    ).toBe("true");
    expect(
      last(d.calls("hylla_link_candidates"))?.request as { mode: LinkMode },
    ).toMatchObject({ mode: "card" });
  });

  it("picks a comment inside its card, as lines inside a file: the card, then the comment, and the link names both (DL-687 item 3)", async () => {
    const { box, d } = open();
    const input = await openPicker(box);
    fireEvent.click(screen.getByRole("tab", { name: "Comment" }));
    // First the card, this one offered first.
    expect(
      await screen.findByRole("option", { name: /This card/ }),
    ).toBeTruthy();
    // The words that find the card are not kept to search its comments.
    typeInQuery(input, "attach");
    fireEvent.click(
      await screen.findByRole("option", { name: /Attachments ride the board/ }),
    );
    expect((input as HTMLInputElement).value).toBe("");
    // Then its comments, the card named over them, with a way back.
    expect(
      await screen.findByText("Comments on Attachments ride the board"),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Back to cards" })).toBeTruthy();
    expect(
      last(d.calls("hylla_link_candidates"))?.request as Record<
        string,
        unknown
      >,
    ).toMatchObject({ mode: "comment", in_card: "card-2" });
    fireEvent.click(
      await screen.findByRole("option", { name: /A linked file is a pointer/ }),
    );
    await waitFor(() =>
      expect(seen.text).toBe(
        "See [Comment by planner on Attachments ride the board](./ref/r1)",
      ),
    );
    expect(seen.links).toEqual([
      { key: "r1", target: { kind: "comment", id: "comment-1" } },
    ]);
  });

  it("on the phone, a swipe across the list moves between the modes", async () => {
    vi.stubEnv("MODE", "mobile");
    const { box } = open();
    await openPicker(box);
    const picker = document.querySelector("[data-link-picker]") as HTMLElement;
    const swipe = (fromX: number, toX: number) => {
      fireEvent.touchStart(picker, {
        touches: [{ clientX: fromX, clientY: 300 }],
      });
      fireEvent.touchEnd(picker, {
        changedTouches: [{ clientX: toX, clientY: 305 }],
      });
    };
    swipe(300, 100);
    expect(
      screen
        .getByRole("tab", { name: "Comment" })
        .getAttribute("aria-selected"),
    ).toBe("true");
    swipe(100, 300);
    swipe(100, 300);
    expect(
      screen.getByRole("tab", { name: "File" }).getAttribute("aria-selected"),
    ).toBe("true");
    // A finger moving down the list scrolls it and changes nothing.
    fireEvent.touchStart(picker, { touches: [{ clientX: 200, clientY: 100 }] });
    fireEvent.touchEnd(picker, {
      changedTouches: [{ clientX: 260, clientY: 400 }],
    });
    expect(
      screen.getByRole("tab", { name: "File" }).getAttribute("aria-selected"),
    ).toBe("true");
  });

  it("passes axe, every rule, with the picker open: nothing the box may not carry", async () => {
    const { box } = open();
    await openPicker(box);
    const result = await axe.run(screen.getByTestId("composer"), {
      // jsdom draws no colours to measure.
      rules: { "color-contrast": { enabled: false } },
    });
    expect(
      result.violations.map((v) => ({
        id: v.id,
        nodes: v.nodes.map((n) => n.html),
      })),
    ).toEqual([]);
  });
});

describe("the wait before the picker asks", () => {
  // Only the timers: the desktop's answers still cross the IPC mock as
  // promises, and `settle` lets them land.
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  /** Lets every answer asked so far land and draw. */
  async function settle(): Promise<void> {
    for (let i = 0; i < 3; i++) {
      await act(async () => {
        await new Promise((r) => setImmediate(r));
      });
    }
  }

  /** Opens the picker in the box, its first page drawn. */
  async function openNow(box: HTMLTextAreaElement): Promise<HTMLInputElement> {
    box.focus();
    typeInBox(box, "[[");
    await settle();
    return screen.getByRole("combobox", {
      name: "Link to",
    }) as HTMLInputElement;
  }

  function queries(d: ReturnType<typeof open>["d"]): string[] {
    return d
      .calls("hylla_link_candidates")
      .map((c) => (c.request as { query: string }).query);
  }

  const RIDE = pageOf("card", [
    { kind: "card", id: "card-9", title: "Ride along", column: "backlog" },
  ]);
  const RIDE_ON_WORDS: Answer = (args) =>
    (args.request as { query: string }).query === "" ? PAGE(args) : RIDE;

  it("asks at once as it opens, with nothing typed", async () => {
    const { box, d } = open();
    await openNow(box);
    expect(queries(d)).toEqual([""]);
    expect(
      screen.getByRole("option", { name: /Attachments ride the board/ }),
    ).toBeTruthy();
  });

  it("three letters typed within the wait make one call, with all three", async () => {
    const { box, d } = open({ page: RIDE_ON_WORDS });
    const input = await openNow(box);
    typeInQuery(input, "r");
    act(() => vi.advanceTimersByTime(50));
    typeInQuery(input, "i");
    act(() => vi.advanceTimersByTime(50));
    typeInQuery(input, "d");
    await settle();
    // The letters show at once; the old rows stay, said to be searching.
    expect(input.value).toBe("rid");
    expect(queries(d)).toEqual([""]);
    expect(screen.getByRole("status").textContent).toBe("Searching…");
    expect(screen.getByRole("listbox").getAttribute("aria-busy")).toBe("true");
    expect(
      screen.getByRole("option", { name: /Attachments ride the board/ }),
    ).toBeTruthy();
    act(() => vi.advanceTimersByTime(LINK_PICKER_PAUSE_MS - 1));
    await settle();
    expect(queries(d)).toEqual([""]);
    act(() => vi.advanceTimersByTime(1));
    await settle();
    expect(queries(d)).toEqual(["", "rid"]);
    expect(screen.getByRole("option", { name: /Ride along/ })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("never says no match for words not yet asked about", async () => {
    const none = pageOf("card", []);
    const { box } = open({
      page: (args) =>
        (args.request as { query: string }).query === "" ? none : RIDE,
    });
    const input = await openNow(box);
    expect(screen.getByText("No card matches.")).toBeTruthy();
    typeInQuery(input, "ri");
    await settle();
    expect(screen.queryByText("No card matches.")).toBeNull();
    expect(screen.getByText("Looking…")).toBeTruthy();
    act(() => vi.advanceTimersByTime(LINK_PICKER_PAUSE_MS));
    await settle();
    expect(screen.getByRole("option", { name: /Ride along/ })).toBeTruthy();
  });

  it("a mode change asks at once, with the words typed, and not again after the wait", async () => {
    const { box, d } = open();
    const input = await openNow(box);
    typeInQuery(input, "ri");
    fireEvent.click(screen.getByRole("tab", { name: "File" }));
    await settle();
    const asked = () =>
      d
        .calls("hylla_link_candidates")
        .map((c) => c.request as { mode: LinkMode; query: string })
        .map(({ mode, query }) => ({ mode, query }));
    expect(asked()).toEqual([
      { mode: "card", query: "" },
      { mode: "file", query: "ri" },
    ]);
    act(() => vi.advanceTimersByTime(LINK_PICKER_PAUSE_MS * 2));
    await settle();
    expect(asked()).toHaveLength(2);
  });

  it("a card picked in Comment mode opens its comments at once, and the words typed are never asked", async () => {
    const { box, d } = open();
    const input = await openNow(box);
    fireEvent.click(screen.getByRole("tab", { name: "Comment" }));
    await settle();
    typeInQuery(input, "att");
    fireEvent.click(
      screen.getByRole("option", { name: /Attachments ride the board/ }),
    );
    await settle();
    expect(
      last(d.calls("hylla_link_candidates"))?.request as Record<
        string,
        unknown
      >,
    ).toMatchObject({ mode: "comment", in_card: "card-2", query: "" });
    act(() => vi.advanceTimersByTime(LINK_PICKER_PAUSE_MS * 2));
    await settle();
    expect(queries(d)).toEqual(["", "", ""]);
    expect(
      screen.getByRole("option", { name: /A linked file is a pointer/ }),
    ).toBeTruthy();
  });

  it("Show more asks at once, for the list on screen", async () => {
    const { box, d } = open({
      page: ({ request }) => {
        const start = (request as { cursor?: number }).cursor ?? 0;
        return pageOf(
          "card",
          Array.from({ length: 50 }, (_, i) => ({
            kind: "card" as const,
            id: `card-${start + i}`,
            title: `Card ${start + i}`,
            column: "backlog",
          })),
          { start, total: 120, next: start + 50 },
        );
      },
    });
    const input = await openNow(box);
    typeInQuery(input, "x");
    fireEvent.click(screen.getByRole("button", { name: "Show 50 more" }));
    await settle();
    expect(
      d
        .calls("hylla_link_candidates")
        .map((c) => c.request as { query: string; cursor?: number })
        .map(({ query, cursor }) => ({ query, cursor })),
    ).toEqual([
      { query: "", cursor: undefined },
      { query: "", cursor: 50 },
    ]);
  });

  it("Return in the wait asks at once and picks nothing until the answer is drawn", async () => {
    const { box, d } = open({ page: RIDE_ON_WORDS });
    const input = await openNow(box);
    typeInQuery(input, "ride");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(queries(d)).toEqual(["", "ride"]);
    await settle();
    expect(seen.text).toBe("See [[");
    expect(seen.links).toEqual([]);
    expect(screen.getByRole("option", { name: /Ride along/ })).toBeTruthy();
    act(() => vi.advanceTimersByTime(LINK_PICKER_PAUSE_MS * 2));
    await settle();
    expect(queries(d)).toEqual(["", "ride"]);
    fireEvent.keyDown(input, { key: "Enter" });
    await settle();
    expect(seen.text).toBe("See [Ride along](./ref/r1)");
  });

  it("asks nothing once closed in the wait", async () => {
    const { box, d } = open();
    const input = await openNow(box);
    typeInQuery(input, "ab");
    fireEvent.keyDown(input, { key: "Escape" });
    await settle();
    expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull();
    act(() => vi.advanceTimersByTime(LINK_PICKER_PAUSE_MS * 2));
    await settle();
    expect(queries(d)).toEqual([""]);
    expect(seen.text).toBe("See [[ab");
  });
});

describe("the line chooser", () => {
  /** Turns the picker to File, its row for the file on the list. */
  async function toFiles() {
    fireEvent.click(screen.getByRole("tab", { name: "File" }));
    await screen.findByRole("option", { name: /attachment\.rs/ });
  }

  async function chooseFile() {
    const opened = open();
    const input = await openPicker(opened.box);
    await toFiles();
    fireEvent.keyDown(input, { key: "Enter" });
    await screen.findByRole("group", { name: "Lines of attachment.rs" });
    return opened;
  }

  /**
   * Where focus is the moment a node `drawn` matches enters the page: a
   * mutation observer's callback runs before any effect React schedules for
   * later, so focus moved after the draw is not yet seen.
   */
  function focusWhenDrawn(drawn: (el: Element) => boolean): {
    seen: () => Element | null | undefined;
    stop: () => void;
  } {
    let at: Element | null | undefined;
    const watch = new MutationObserver((records) => {
      if (at !== undefined) return;
      for (const r of records)
        for (const n of r.addedNodes)
          if (
            n instanceof Element &&
            (drawn(n) || [...n.querySelectorAll("*")].some(drawn))
          ) {
            at = document.activeElement;
            return;
          }
    });
    watch.observe(document.body, { childList: true, subtree: true });
    return { seen: () => at, stop: () => watch.disconnect() };
  }

  it("has focus in First line as its lines are drawn, never a moment in the hidden search", async () => {
    const opened = open();
    const input = await openPicker(opened.box);
    await toFiles();
    const watch = focusWhenDrawn((el) => el.tagName === "FIELDSET");
    fireEvent.keyDown(input, { key: "Enter" });
    await screen.findByRole("group", { name: "Lines of attachment.rs" });
    watch.stop();
    expect(watch.seen()).toBe(
      screen.getByRole("spinbutton", { name: "First line" }),
    );
  });

  it("has focus on Back as a refusal is drawn, never a moment in the hidden search", async () => {
    const opened = open({
      probe: () => {
        throw { error: "Stored with Git LFS: Hylla can't pin its lines." };
      },
    });
    const input = await openPicker(opened.box);
    await toFiles();
    const watch = focusWhenDrawn(
      (el) => el.tagName === "BUTTON" && el.textContent === "Back",
    );
    fireEvent.keyDown(input, { key: "Enter" });
    await screen.findByRole("alert");
    watch.stop();
    expect(watch.seen()).toBe(screen.getByRole("button", { name: "Back" }));
  });

  it("says the commit, the branch, that uncommitted edits stay out, and that it adds to the card's files", async () => {
    await chooseFile();
    expect(screen.getByText(/Pinned to commit abcdef1 on main/)).toBeTruthy();
    expect(
      screen.getByText("Your uncommitted edits are not in this link."),
    ).toBeTruthy();
    expect(screen.getByText(/Adds to this card's files/)).toBeTruthy();
    expect(
      (screen.getByRole("spinbutton", { name: "First line" }) as HTMLElement)
        .ownerDocument.activeElement,
    ).toBe(screen.getByRole("spinbutton", { name: "First line" }));
  });

  it("links the lines picked, pinned by the desktop, and the link joins the draft", async () => {
    const { d } = await chooseFile();
    expect(last(d.calls("hylla_link_probe"))).toEqual({
      request: { path: FILE },
    });
    fireEvent.change(screen.getByRole("spinbutton", { name: "First line" }), {
      target: { value: "540" },
    });
    fireEvent.change(screen.getByRole("spinbutton", { name: "Last line" }), {
      target: { value: "585" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Link these lines" }));
    await waitFor(() =>
      expect(seen.text).toBe("See [attachment.rs L540–585](./ref/r1)"),
    );
    expect(seen.links).toEqual([
      {
        key: "r1",
        target: { kind: "file", path: FILE, lines: { start: 540, end: 585 } },
      },
    ]);
  });

  it("links the whole file when no line is given", async () => {
    await chooseFile();
    fireEvent.click(screen.getByRole("button", { name: "Link these lines" }));
    await waitFor(() =>
      expect(seen.text).toBe("See [attachment.rs](./ref/r1)"),
    );
    expect(seen.links).toEqual([
      { key: "r1", target: { kind: "file", path: FILE } },
    ]);
  });

  it("refuses lines past the file's end, in words, and links nothing", async () => {
    await chooseFile();
    fireEvent.change(screen.getByRole("spinbutton", { name: "First line" }), {
      target: { value: "9000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Link these lines" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "This file has lines 1 to 600.",
    );
    expect(seen.links).toEqual([]);
  });

  it("refuses a line before the first, in words, and links nothing", async () => {
    await chooseFile();
    fireEvent.change(screen.getByRole("spinbutton", { name: "First line" }), {
      target: { value: "0" },
    });
    fireEvent.change(screen.getByRole("spinbutton", { name: "Last line" }), {
      target: { value: "5" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Link these lines" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "This file has lines 1 to 600.",
    );
    expect(seen.links).toEqual([]);
    expect(seen.text).toBe("See [[");
  });

  it("Esc goes back to the list on the file, so Return opens it again", async () => {
    await chooseFile();
    fireEvent.keyDown(screen.getByRole("spinbutton", { name: "First line" }), {
      key: "Escape",
    });
    const input = await screen.findByRole("combobox", { name: "Link to" });
    await waitFor(() => expect(document.activeElement).toBe(input));
    await waitFor(() =>
      expect(
        document.getElementById(
          input.getAttribute("aria-activedescendant") ?? "",
        )?.textContent,
      ).toContain("attachment.rs"),
    );
    fireEvent.keyDown(input, { key: "Enter" });
    expect(
      await screen.findByRole("group", { name: "Lines of attachment.rs" }),
    ).toBeTruthy();
  });

  it("Return in a line field links, and never sends the comment", async () => {
    await chooseFile();
    const first = screen.getByRole("spinbutton", { name: "First line" });
    fireEvent.change(first, { target: { value: "3" } });
    const submit = vi.fn((e: Event) => e.preventDefault());
    screen.getByTestId("composer").addEventListener("submit", submit);
    fireEvent.keyDown(first, { key: "Enter" });
    await waitFor(() =>
      expect(seen.text).toBe("See [attachment.rs L3](./ref/r1)"),
    );
    expect(submit).not.toHaveBeenCalled();
  });

  it("says first that an untracked file is not committed", async () => {
    const opened = open({
      probe: () => ({
        ...COMMITTED,
        place: "untracked",
        commit: undefined,
        branch: undefined,
        uncommitted_edits: false,
      }),
    });
    const input = await openPicker(opened.box);
    await toFiles();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(
      await screen.findByText(
        "Not committed. If this file changes, this link can't show these lines. Commit it to keep them.",
      ),
    ).toBeTruthy();
  });

  it("says first that a file outside the project is copied in", async () => {
    const opened = open({
      probe: () => ({
        ...COMMITTED,
        place: "copied_in",
        commit: undefined,
        branch: undefined,
        uncommitted_edits: false,
      }),
    });
    const input = await openPicker(opened.box);
    await toFiles();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(
      await screen.findByText("Copied in: it is outside the project."),
    ).toBeTruthy();
  });

  it("shows the desktop's refusal, as for a Git LFS file, and offers no Link", async () => {
    const opened = open({
      probe: () => {
        throw { error: "Stored with Git LFS: Hylla can't pin its lines." };
      },
    });
    const input = await openPicker(opened.box);
    await toFiles();
    fireEvent.keyDown(input, { key: "Enter" });
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Stored with Git LFS: Hylla can't pin its lines.",
    );
    expect(
      screen.queryByRole("button", { name: "Link these lines" }),
    ).toBeNull();
  });
});

describe("on the phone", () => {
  it("has a Close button with its word, at least 44 points, that closes it with no hardware key", async () => {
    vi.stubEnv("MODE", "mobile");
    const { box } = open();
    await openPicker(box);
    const close = screen.getByRole("button", {
      name: "Close, keep [[ as text",
    });
    expect(close.textContent).toContain("Close");
    // The shared finger size, `--touch-target`, which the real app measures.
    expect(close.getAttribute("data-size")).toBe("touch");
    fireEvent.click(close);
    await waitFor(() =>
      expect(screen.queryByRole("combobox", { name: "Link to" })).toBeNull(),
    );
    expect(seen.text).toBe("See [[");
  });
});

describe("what is sent", () => {
  it("sends only the links whose key the text still holds", () => {
    const links: LinkRequest[] = [
      { key: "r1", target: { kind: "card", id: "a" } },
      { key: "r2", target: { kind: "card", id: "b" } },
    ];
    expect(linksInText("See [a](./ref/r1).", links)).toEqual([links[0]]);
    expect(linksInText("See [a](./ref/r12).", links)).toEqual([]);
  });

  it("a comment carries its links to the desktop", async () => {
    const d = desktop({
      hylla_card_comment: () => ({ node_id: "n1" }),
    });
    const links: LinkRequest[] = [
      { key: "r1", target: { kind: "card", id: "card-2" } },
    ];
    await d.client.kanbanCardComment(
      "card-1",
      "k1",
      "See [x](./ref/r1)",
      ["planner"],
      [],
      [],
      links,
    );
    expect(d.calls("hylla_card_comment")[0]).toEqual({
      request: {
        card_id: "card-1",
        key: "k1",
        text: "See [x](./ref/r1)",
        to: ["planner"],
        links,
      },
    });
  });

  it("a reply and a new card carry their links to the desktop", async () => {
    const d = desktop({
      hylla_card_answer: () => ({ answer_id: "a1" }),
      hylla_card_create: () => ({ node_id: "n2" }),
    });
    const links: LinkRequest[] = [
      { key: "r1", target: { kind: "comment", id: "comment-1" } },
    ];
    await d.client.kanbanCardAnswer(
      "card-1",
      "q1",
      "As [x](./ref/r1)",
      ["planner"],
      [],
      links,
    );
    await d.client.kanbanCardCreate({
      key: "k2",
      title: "T",
      body: "See [x](./ref/r1)",
      column: "backlog",
      to: ["planner"],
      attachments: [],
      links,
    });
    expect(d.calls("hylla_card_answer")[0]).toEqual({
      request: {
        card_id: "card-1",
        question_id: "q1",
        text: "As [x](./ref/r1)",
        to: ["planner"],
        links,
      },
    });
    expect(d.calls("hylla_card_create")[0]).toEqual({
      request: {
        key: "k2",
        title: "T",
        body: "See [x](./ref/r1)",
        column: "backlog",
        to: ["planner"],
        links,
      },
    });
  });
});
