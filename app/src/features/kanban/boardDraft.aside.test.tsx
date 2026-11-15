// @vitest-environment jsdom

import {
  deviceDrafts,
  installedDeviceDrafts,
  readFieldDraft,
  useFieldDraft,
} from "@/lib/fieldDraft";
import {
  type MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type { DraftTarget, HyllaClient, LinkRequest } from "@/lib/hylla";
import { asidesOf } from "@/lib/setAside";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { type ReactElement, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useBoardDraft } from "./boardDraft";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { DraftConflict } from "./boardDraftNotices";
import { desktop } from "./desktop.test-support";

const toastError = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast: { error: toastError, dismiss: vi.fn() } }));

/** Set to make every aside fail, as a store that cannot take one does. */
const refuse = vi.hoisted(() => ({ aside: false }));
vi.mock("@/lib/setAside", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/setAside")>();
  return {
    ...actual,
    setAsideKept: (...args: Parameters<typeof actual.setAsideKept>) =>
      refuse.aside
        ? Promise.reject(new Error("your saved drafts are still opening"))
        : actual.setAsideKept(...args),
  };
});

// Hylla's own client runs for real; the desktop answers through Tauri's IPC
// mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A choice in a clash never drops words: what it takes out of the box, or
 * saves over on the board, is set aside on this device first, and a choice
 * whose words cannot be set aside is not made.
 */

let recovery: MemoryRecoveryStore;
beforeEach(() => {
  recovery = stubDraftStorage().recovery;
});
afterEach(() => {
  refuse.aside = false;
  toastError.mockReset();
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const CARD = "hylla.work@main/card/aside";
const TARGET: DraftTarget = { card_id: CARD };
const KEY = "aside-box";

function Box({ client }: { client: HyllaClient }): ReactElement {
  const [text, setText, textSent] = useFieldDraft(KEY);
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
      <button
        type="button"
        onClick={() => {
          textSent();
          setText("");
          void draft.sent();
        }}
      >
        Send
      </button>
      <button
        type="button"
        onClick={() =>
          setLinks([
            ...links,
            {
              key: `l${links.length + 1}`,
              target: { kind: "card", id: `card-${links.length + 1}` },
            },
          ])
        }
      >
        Link a card
      </button>
      <button type="button" onClick={() => setTo([...to, "planner"])}>
        Send to planner
      </button>
      <output data-testid="links">{JSON.stringify(links)}</output>
      <output data-testid="to">{JSON.stringify(to)}</output>
      <DraftConflict draft={draft} />
    </div>
  );
}

/** The `n`th link "Link a card" adds. */
const cardLink = (n: number): LinkRequest => ({
  key: `l${n}`,
  target: { kind: "card", id: `card-${n}` },
});
const linkCard = () =>
  fireEvent.click(screen.getByRole("button", { name: "Link a card" }));
const sendToPlanner = () =>
  fireEvent.click(screen.getByRole("button", { name: "Send to planner" }));
const shown = (id: "links" | "to"): unknown =>
  JSON.parse(screen.getByTestId(id).textContent ?? "null");

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
const asides = () =>
  asidesOf(installedDeviceDrafts(), CARD)?.map(({ text, from }) => ({
    text,
    from,
  }));
const everyBox = () => structuredClone(deviceDrafts().under(""));
/** Each aside whole, as the card lists it, without its key. */
const wholeAsides = () =>
  asidesOf(installedDeviceDrafts(), CARD)?.map(({ key: _, ...rest }) => rest);

function setUp() {
  const board = new DraftBoard();
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  return { board, d };
}

/**
 * The box holds `mine`, saved over `first`; then another device saves
 * `theirs`, and the box's next save is refused with it: the clash shows.
 */
async function changedElsewhere(
  first: string,
  theirs: string,
  mine: string,
  {
    theirTo = [],
    theirLinks = [],
    before = () => {},
  }: {
    theirTo?: string[];
    theirLinks?: LinkRequest[];
    /** Done in the box just before `mine` is typed. */
    before?: () => void;
  } = {},
): Promise<ReturnType<typeof setUp>> {
  const s = setUp();
  render(<Box client={s.d.client} />);
  await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
  fireEvent.change(box(), { target: { value: first } });
  await waitFor(() => expect(s.board.read(TARGET)?.text).toBe(first));
  s.board.put(TARGET, theirs, theirTo, theirLinks);
  before();
  fireEvent.change(box(), { target: { value: mine } });
  const clash = await screen.findByTestId("draft-clash", {}, { timeout: 3000 });
  expect(clash.textContent).toContain(theirs);
  return s;
}

/** The box held `words`, saved; another device sent them: the clash shows. */
async function removedElsewhere(
  words: string,
): Promise<ReturnType<typeof setUp>> {
  const s = setUp();
  const first = render(<Box client={s.d.client} />);
  await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
  fireEvent.change(box(), { target: { value: words } });
  await waitFor(() => expect(s.board.read(TARGET)?.text).toBe(words));
  await waitFor(() =>
    expect(
      JSON.parse(localStorage.getItem(`hylla:board-draft:${KEY}`) ?? "null")
        ?.base,
    ).toBe(s.board.read(TARGET)?.version),
  );
  first.unmount();
  s.board.deleteDraft(TARGET);
  render(<Box client={s.d.client} />);
  await screen.findByTestId("draft-clash", {}, { timeout: 3000 });
  return s;
}

describe("a clash choice sets aside what it drops", () => {
  it("Use the text in this box sets the board's other version aside, keeps the box, and saves it", async () => {
    const { board } = await changedElsewhere(
      "start",
      "The phone's version",
      "The Mac's version",
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    expect(asides()).toEqual([
      { text: "The phone's version", from: "board-version" },
    ]);
    expect(box().value).toBe("The Mac's version");
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("The Mac's version"),
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("Use the board's version sets the box's words aside, and shows the board's", async () => {
    await changedElsewhere("start", "The phone's version", "The Mac's version");
    fireEvent.click(
      screen.getByRole("button", { name: "Use the board's version" }),
    );
    expect(asides()).toEqual([{ text: "The Mac's version", from: "box-text" }]);
    await waitFor(() => expect(box().value).toBe("The phone's version"));
    expect(readFieldDraft(KEY)).toBe("The phone's version");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("Clear this box sets the cleared words aside", async () => {
    await removedElsewhere("Words sent on the phone");
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    expect(asides()).toEqual([
      { text: "Words sent on the phone", from: "box-text" },
    ]);
    await waitFor(() => expect(box().value).toBe(""));
    expect(readFieldDraft(KEY)).toBe("");
  });

  it("keeps the whole main body when the box held only a later addition", async () => {
    const main = [
      "The plan, in full.",
      "",
      "First, the store keeps one record per box.",
      "Second, the board keeps one draft per box.",
      "Third, nothing typed is ever dropped.",
    ].join("\n");
    const { board } = await changedElsewhere(
      "A later",
      main,
      "A later addition.",
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    expect(asides()).toEqual([{ text: main, from: "board-version" }]);
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("A later addition."),
    );
    expect(box().value).toBe("A later addition.");
  });
});

describe("a clash choice sets aside the whole draft it drops", () => {
  it("Use the board's version keeps the box's text, recipients and links", async () => {
    await changedElsewhere(
      "start",
      "The phone's version",
      "The Mac's version",
      {
        before: () => {
          linkCard();
          sendToPlanner();
        },
      },
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Use the board's version" }),
    );
    expect(wholeAsides()).toEqual([
      {
        text: "The Mac's version",
        from: "box-text",
        to: ["planner"],
        links: [cardLink(1)],
      },
    ]);
    await waitFor(() => expect(box().value).toBe("The phone's version"));
    expect(shown("links")).toEqual([]);
  });

  it("Use the board's version keeps the links of a box with no text", async () => {
    await changedElsewhere("start", "The phone's version", "", {
      before: linkCard,
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Use the board's version" }),
    );
    expect(wholeAsides()).toEqual([
      { text: "", from: "box-text", links: [cardLink(1)] },
    ]);
    await waitFor(() => expect(box().value).toBe("The phone's version"));
    expect(shown("links")).toEqual([]);
  });

  it("Clear this box keeps the links of a box with no text", async () => {
    const s = setUp();
    render(<Box client={s.d.client} />);
    await waitFor(() => expect(s.d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "start" } });
    await waitFor(() => expect(s.board.read(TARGET)?.text).toBe("start"));
    s.board.deleteDraft(TARGET);
    linkCard();
    fireEvent.change(box(), { target: { value: "" } });
    await screen.findByRole(
      "button",
      { name: "Clear this box" },
      {
        timeout: 3000,
      },
    );
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    expect(wholeAsides()).toEqual([
      { text: "", from: "box-text", links: [cardLink(1)] },
    ]);
    await waitFor(() => expect(shown("links")).toEqual([]));
  });

  it("Use the text in this box keeps the board version's recipients and links", async () => {
    const other = cardLink(9);
    await changedElsewhere(
      "start",
      "The phone's version",
      "The Mac's version",
      {
        theirTo: ["fe"],
        theirLinks: [other],
      },
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    expect(wholeAsides()).toEqual([
      {
        text: "The phone's version",
        from: "board-version",
        to: ["fe"],
        links: [other],
      },
    ]);
  });

  it("Use the text in this box keeps a board version that holds links and no text", async () => {
    const other = cardLink(9);
    await changedElsewhere("start", "", "The Mac's version", {
      theirLinks: [other],
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    expect(wholeAsides()).toEqual([
      { text: "", from: "board-version", links: [other] },
    ]);
  });
});

describe("a clash choice the box changed under while its aside was written", () => {
  const isAside = (key: string) => key.startsWith("aside/");
  const settle = () => act(() => new Promise((r) => setTimeout(r, 0)));

  for (const [what, change] of [
    ["a link added", linkCard],
    ["a recipient added", sendToPlanner],
  ] as const) {
    it(`Use the board's version with ${what} meanwhile: is not made, and the clash stays`, async () => {
      const { board } = await changedElsewhere(
        "start",
        "The phone's version",
        "The Mac's version",
        { before: linkCard },
      );
      recovery.holdIf = isAside;
      fireEvent.click(
        screen.getByRole("button", { name: "Use the board's version" }),
      );
      await settle();
      expect(recovery.heldCount).toBe(1);
      const links = shown("links");
      const to = shown("to");
      change();
      expect(shown(what === "a link added" ? "links" : "to")).not.toEqual(
        what === "a link added" ? links : to,
      );
      const now = { links: shown("links"), to: shown("to") };
      await act(async () => recovery.answerHeld());
      await act(() => new Promise((r) => setTimeout(r, 800)));
      expect(screen.getByTestId("draft-clash")).toBeTruthy();
      expect(box().value).toBe("The Mac's version");
      expect({ links: shown("links"), to: shown("to") }).toEqual(now);
      expect(board.read(TARGET)?.text).toBe("The phone's version");
    });
  }
});

describe("a clash choice whose words cannot be set aside", () => {
  for (const choice of [
    "Use the text in this box",
    "Use the board's version",
  ]) {
    it(`${choice}: changes nothing, keeps the clash, and says why`, async () => {
      const { board, d } = await changedElsewhere(
        "start",
        "The phone's version",
        "The Mac's version",
      );
      // The refused save is answered before the clash shows; nothing else is on its way.
      const saves = d.calls("hylla_draft_save").length;
      const kept = everyBox();
      refuse.aside = true;
      fireEvent.click(screen.getByRole("button", { name: choice }));
      await act(() => new Promise((r) => setTimeout(r, 800)));
      expect(screen.getByTestId("draft-clash")).toBeTruthy();
      expect(box().value).toBe("The Mac's version");
      expect(board.read(TARGET)?.text).toBe("The phone's version");
      expect(d.calls("hylla_draft_save")).toHaveLength(saves);
      expect(everyBox()).toEqual(kept);
      expect(toastError).toHaveBeenCalledWith(
        "What you type here is not being kept",
        expect.objectContaining({
          description: expect.stringContaining("still opening"),
        }),
      );
    });
  }

  it("Clear this box: changes nothing, keeps the clash, and says why", async () => {
    await removedElsewhere("Words sent on the phone");
    const kept = everyBox();
    refuse.aside = true;
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    expect(screen.getByTestId("draft-clash")).toBeTruthy();
    expect(box().value).toBe("Words sent on the phone");
    expect(everyBox()).toEqual(kept);
    await waitFor(() => expect(toastError).toHaveBeenCalled());
  });
});

describe("a clash choice waits until the words it drops are on disk", () => {
  const isAside = (key: string) => key.startsWith("aside/");
  const settle = () => act(() => new Promise((r) => setTimeout(r, 0)));
  const choices = [
    {
      name: "Use the text in this box",
      dropped: { text: "The phone's version", from: "board-version" },
      made: async (board: DraftBoard) => {
        await waitFor(() =>
          expect(board.read(TARGET)?.text).toBe("The Mac's version"),
        );
        expect(box().value).toBe("The Mac's version");
      },
    },
    {
      name: "Use the board's version",
      dropped: { text: "The Mac's version", from: "box-text" },
      made: async () => {
        await waitFor(() => expect(box().value).toBe("The phone's version"));
        expect(readFieldDraft(KEY)).toBe("The phone's version");
      },
    },
  ];

  /** The clash, both texts where they were: nothing dropped yet. */
  async function nothingDropped(board: DraftBoard): Promise<void> {
    expect(screen.getByTestId("draft-clash")).toBeTruthy();
    expect(box().value).toBe("The Mac's version");
    expect(readFieldDraft(KEY)).toBe("The Mac's version");
    expect(board.read(TARGET)?.text).toBe("The phone's version");
  }

  for (const { name, dropped, made } of choices) {
    it(`${name}: drops nothing while the aside's write is on its way, then is made once it is written`, async () => {
      const { board, d } = await changedElsewhere(
        "start",
        "The phone's version",
        "The Mac's version",
      );
      const saves = d.calls("hylla_draft_save").length;
      recovery.holdIf = isAside;
      fireEvent.click(screen.getByRole("button", { name }));
      await settle();
      expect(recovery.heldCount).toBe(1);
      await nothingDropped(board);
      expect(d.calls("hylla_draft_save")).toHaveLength(saves);
      for (const b of screen.getAllByRole("button", {
        name: /Use the text in this box|Use the board's version/,
      })) {
        expect(b.getAttribute("aria-disabled")).toBe("true");
      }
      // A second press, of either choice, makes no second aside.
      fireEvent.click(
        screen.getByRole("button", { name: "Use the text in this box" }),
      );
      fireEvent.click(
        screen.getByRole("button", { name: "Use the board's version" }),
      );
      await settle();
      expect(recovery.heldCount).toBe(1);
      expect(asides()).toEqual([dropped]);

      await act(async () => recovery.answerHeld());
      await made(board);
      expect(screen.queryByTestId("draft-clash")).toBe(null);
      expect(asides()).toEqual([dropped]);
    });

    it(`${name}: drops nothing when the aside's write fails, and keeps the clash`, async () => {
      const { board } = await changedElsewhere(
        "start",
        "The phone's version",
        "The Mac's version",
      );
      recovery.holdIf = isAside;
      fireEvent.click(screen.getByRole("button", { name }));
      await settle();
      await act(async () => recovery.answerHeld(new Error("the disk is full")));
      await waitFor(() =>
        expect(toastError).toHaveBeenCalledWith(
          "What you type here is not being kept",
          expect.objectContaining({
            description: expect.stringContaining("the disk is full"),
          }),
        ),
      );
      await act(() => new Promise((r) => setTimeout(r, 800)));
      await nothingDropped(board);
      expect(
        screen
          .getByRole("button", { name: "Use the text in this box" })
          .getAttribute("aria-disabled"),
      ).toBe(null);
    });
  }
});

describe("Put both in this box", () => {
  const BOTH = "Put both in this box";
  const choiceNames = () =>
    [...screen.getByTestId("draft-clash").querySelectorAll("button")].map(
      (b) => b.textContent,
    );

  it("is offered beside the two choices while the board holds a version", async () => {
    await changedElsewhere("start", "The phone's version", "The Mac's version");
    expect(choiceNames()).toEqual([
      "Use the text in this box",
      "Use the board's version",
      BOTH,
    ]);
  });

  // A link key written inside code may be the person's literal words; the
  // join would have to rename it by its bytes, so it is not offered there.
  it("is not offered where the board's version names a link key inside code", async () => {
    await changedElsewhere(
      "start",
      "Write `[sample](./ref/r1)` to link [the plan](./ref/r1).",
      "The Mac's version",
      {
        theirLinks: [
          { key: "r1", target: { kind: "card", id: "card-the-plan" } },
        ],
      },
    );
    expect(choiceNames()).toEqual([
      "Use the text in this box",
      "Use the board's version",
    ]);
  });

  it("is not offered once the draft was sent or removed elsewhere", async () => {
    await removedElsewhere("Words sent on the phone");
    expect(choiceNames()).toEqual(["Keep it as a draft", "Clear this box"]);
  });

  it("puts the board's version, a blank line, then the box's text in the box, saves that as the draft, and sets nothing aside", async () => {
    const { board } = await changedElsewhere(
      "start",
      "The phone's version",
      "The Mac's version",
      { theirTo: ["fe"], before: sendToPlanner },
    );
    fireEvent.click(screen.getByRole("button", { name: BOTH }));
    const both = "The phone's version\n\nThe Mac's version";
    await waitFor(() => expect(box().value).toBe(both));
    await waitFor(() => expect(board.read(TARGET)?.text).toBe(both));
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(readFieldDraft(KEY)).toBe(both);
    expect(shown("to")).toEqual(["planner"]);
    expect(board.read(TARGET)?.to).toEqual(["planner"]);
    expect(asides()).toEqual([]);
  });

  it("keeps the links of both, the board's renamed where its key points elsewhere", async () => {
    const theirs: LinkRequest = {
      key: "l1",
      target: { kind: "card", id: "card-9" },
    };
    const { board } = await changedElsewhere(
      "start",
      "The phone's [Nine](./ref/l1)",
      "The Mac's [One](./ref/l1)",
      { theirLinks: [theirs], before: linkCard },
    );
    fireEvent.click(screen.getByRole("button", { name: BOTH }));
    const both = "The phone's [Nine](./ref/r1)\n\nThe Mac's [One](./ref/l1)";
    const links = [{ ...theirs, key: "r1" }, cardLink(1)];
    await waitFor(() => expect(board.read(TARGET)?.text).toBe(both));
    expect(board.read(TARGET)?.links).toEqual(links);
    expect(box().value).toBe(both);
    expect(shown("links")).toEqual(links);
    expect(asides()).toEqual([]);
  });

  it("does nothing while another choice waits for its aside to be written", async () => {
    await changedElsewhere("start", "The phone's version", "The Mac's version");
    recovery.holdIf = (key: string) => key.startsWith("aside/");
    fireEvent.click(
      screen.getByRole("button", { name: "Use the board's version" }),
    );
    await act(() => new Promise((r) => setTimeout(r, 0)));
    const put = screen.getByRole("button", { name: BOTH });
    expect(put.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(put);
    expect(box().value).toBe("The Mac's version");
    await act(async () => recovery.answerHeld());
    await waitFor(() => expect(box().value).toBe("The phone's version"));
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });
});
