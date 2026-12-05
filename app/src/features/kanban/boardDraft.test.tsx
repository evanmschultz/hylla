// @vitest-environment jsdom

import type { RecoveryLoaded } from "@/lib/deviceDrafts";
import {
  deviceDrafts,
  fieldPlace,
  startDeviceDrafts,
  useFieldDraft,
} from "@/lib/fieldDraft";
import {
  MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type { DraftTarget, HyllaClient, LinkRequest } from "@/lib/hylla";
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
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from "vitest";
import {
  type BoardDraft,
  flushBoardDrafts,
  type UnsavedDraft,
  unsavedBoardDrafts,
  useBoardDraft,
} from "./boardDraft";
import { DraftBoard } from "./boardDraft.test-support";
import { DraftConflict } from "./boardDraftNotices";
import { desktop } from "./desktop.test-support";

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
 * A comment or answer draft kept on the board, so every device the person
 * uses opens it, with this device's own copy for offline writing.
 */

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
});

const TARGET: DraftTarget = { card_id: "hylla.work@main/card/plan" };
const KEY = "test-box";

function Box({
  client,
  target = TARGET,
}: {
  client: HyllaClient;
  target?: DraftTarget;
}): ReactElement {
  const [text, setText, textSent] = useFieldDraft(KEY);
  const [to, setTo] = useState<string[]>([]);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const draft = useBoardDraft({
    client,
    target,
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
      <p data-testid="to">{to.join(",")}</p>
      <p data-testid="links">{links.map((l) => JSON.stringify(l)).join(",")}</p>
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
      <DraftConflict draft={draft} />
    </div>
  );
}

function setUp(board = new DraftBoard()) {
  const d = desktop(board.answers());
  return { board, d };
}

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
/** What the box holds. */
const typed = () => box().value;

describe("the notices beside a draft, as a card's box says them", () => {
  const state = (over: Partial<BoardDraft>): BoardDraft => ({
    clash: null,
    unsaved: null,
    gone: false,
    archived: null,
    refused: null,
    choosing: false,
    keepMine: () => {},
    takeTheirs: () => {},
    sent: async () => {},
    ...over,
  });
  const shown = () =>
    [...document.querySelectorAll("[data-testid]")].map((e) =>
      e.getAttribute("data-testid"),
    );

  it("says an unreached board only while the card still keeps drafts", () => {
    render(<DraftConflict draft={state({ unsaved: "the link is down" })} />);
    expect(shown()).toEqual(["draft-unsaved"]);
  });

  for (const [why, over] of [
    [
      "archived",
      { archived: "This card is archived. Unarchive it to keep writing." },
    ],
    ["deleted", { gone: true }],
  ] as const) {
    it(`on a card ${why}, says that alone: the board answered, so nothing waits on reaching it`, () => {
      render(
        <DraftConflict
          draft={state({ unsaved: "the link is down", ...over })}
        />,
      );
      expect(shown()).toEqual([
        why === "archived" ? "draft-card-archived" : "draft-card-gone",
      ]);
    });
  }

  it("says a clash beside the archive, never one instead of the other", () => {
    render(
      <DraftConflict
        draft={state({
          clash: { current: null },
          archived: "This card is archived. Unarchive it to keep writing.",
        })}
      />,
    );
    expect(shown()).toEqual(["draft-clash", "draft-card-archived"]);
  });

  const buttons = () => screen.getAllByRole("button").map((b) => b.textContent);

  it("names both versions and the choices, when the board still holds one", () => {
    const current = {
      ...TARGET,
      text: "The phone's words",
      to: [],
      version: "v2",
      at: "2026-01-01T00:00:00Z",
    };
    render(<DraftConflict draft={state({ clash: { current } })} />);
    const clash = screen.getByTestId("draft-clash");
    expect(clash.textContent).toContain(
      "This draft has two versions. Choose one for the box. The other stays listed on this card until you discard it.",
    );
    expect(clash.textContent).toContain("The version saved on the board:");
    expect(buttons()).toEqual(
      expect.arrayContaining([
        "Use the text in this box",
        "Use the board's version",
      ]),
    );
  });

  it("says the draft was sent or removed, and the choices, when the board holds none", () => {
    render(<DraftConflict draft={state({ clash: { current: null } })} />);
    expect(screen.getByTestId("draft-clash").textContent).toContain(
      "This draft was sent or removed on another device. Your text is still in this box.",
    );
    expect(buttons()).toEqual(["Keep it as a draft", "Clear this box"]);
  });
});

describe("a comment draft on the board", () => {
  it("opens what another device saved, picks and all, in an empty box", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "Started on the phone", ["planner"]);
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Started on the phone"));
    expect(screen.getByTestId("to").textContent).toBe("planner");
  });

  it("saves what is typed to the board, with no one picked, over the version read", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "For no one yet" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("For no one yet"),
    );
    expect(board.read(TARGET)?.to).toEqual([]);
    const first = board.read(TARGET)?.version;
    fireEvent.change(box(), { target: { value: "For no one yet, more" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("For no one yet, more"),
    );
    const saves = d.calls("hylla_draft_save");
    expect(
      (saves[saves.length - 1]?.request as { base?: string } | undefined)?.base,
    ).toBe(first);
  });

  it("keeps this device's text and shows the other's when the other device saved since, never losing either", async () => {
    const { board, d } = setUp();
    const read = board.put(TARGET, "Both started here");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Both started here"));
    // The other device saves first.
    board.put(TARGET, "The phone's newer words");
    fireEvent.change(box(), { target: { value: "The Mac's own words" } });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("This draft has two versions.");
    expect(alert.textContent).toContain("The phone's newer words");
    expect(typed()).toBe("The Mac's own words");
    expect(board.read(TARGET)?.text).toBe("The phone's newer words");
    expect(read.version).not.toBe(board.read(TARGET)?.version);
    // Keep mine: saved over what is there now.
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("The Mac's own words"),
    );
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // Rule Zero: both texts are read whole, never through a small box of their
  // own; the composer shows the notice whole, the thread giving way first.
  it("shows the other device's text whole, in no scrolling box of its own", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "start");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("start"));
    board.put(TARGET, "Theirs, and long enough to wrap onto more lines");
    fireEvent.change(box(), { target: { value: "Mine" } });
    const alert = await screen.findByRole("alert");
    expect(alert.hasAttribute("data-composer-whole")).toBe(true);
    const capped = [alert, ...alert.querySelectorAll("*")].filter((e) =>
      /(^|\s)(max-h-|overflow-(y-)?(auto|scroll|hidden))/.test(
        e.getAttribute("class") ?? "",
      ),
    );
    expect(capped.map((e) => e.outerHTML)).toEqual([]);
  });

  it("takes the other device's text when asked", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "start");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("start"));
    board.put(TARGET, "Theirs");
    fireEvent.change(box(), { target: { value: "Mine" } });
    await screen.findByRole("alert");
    fireEvent.click(
      screen.getByRole("button", { name: "Use the board's version" }),
    );
    // Taken once this box's words are set aside on this device.
    await waitFor(() => expect(typed()).toBe("Theirs"));
    expect(screen.queryByRole("alert")).toBeNull();
    // Taken, it is no change of this device's: nothing is saved over it.
    const saves = d.calls("hylla_draft_save").length;
    await act(() => new Promise((r) => setTimeout(r, 900)));
    expect(d.calls("hylla_draft_save")).toHaveLength(saves);
  });

  it("keeps writing offline, says so, and saves to the board once the link is back", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    board.away = true;
    fireEvent.change(box(), { target: { value: "Written on the train" } });
    await screen.findByText(/Saved on this device/);
    expect(board.read(TARGET)).toBeUndefined();
    board.away = false;
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Written on the train"),
      { timeout: 6000 },
    );
    await waitFor(() =>
      expect(screen.queryByText(/Saved on this device/)).toBeNull(),
    );
  });

  it("removes the board's draft once the text is sent", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "To send");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("To send"));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    const clears = d.calls("hylla_draft_clear");
    expect(clears).toHaveLength(1);
    // Gone from the board, its place here goes too.
    await waitFor(() =>
      expect(localStorage.getItem(`hylla:board-draft:${KEY}`)).toBeNull(),
    );
  });

  it("keeps the words of a box whose draft another device sent, shown and asked about, never bringing the draft back", async () => {
    const { board, d } = setUp();
    const saved = board.put(TARGET, "Sent from the phone");
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Sent from the phone"));
    first.unmount();
    // The phone sent it: the board holds it no more.
    expect(
      board.answers().hylla_draft_clear({
        request: { ...TARGET, base: saved.version },
      }),
    ).toEqual({ outcome: "cleared" });
    render(<Box client={d.client} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("sent or removed on another device");
    expect(typed()).toBe("Sent from the phone");
    await act(() => new Promise((r) => setTimeout(r, 900)));
    expect(typed()).toBe("Sent from the phone");
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("takes the board's copy away once the box is emptied", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "Second thoughts", ["planner"]);
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Second thoughts"));
    fireEvent.change(box(), { target: { value: "" } });
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    expect(d.calls("hylla_draft_save")).toEqual([]);
  });

  it("keeps its place with the board under its own key, and forgets it once nothing is left to keep", async () => {
    const { board, d } = setUp();
    const place = () => localStorage.getItem(`hylla:board-draft:${KEY}`);
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Kept" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Kept"));
    const saved = board.read(TARGET)?.version;
    await waitFor(() =>
      expect(JSON.parse(place() ?? "null")?.base).toBe(saved),
    );
    fireEvent.change(box(), { target: { value: "" } });
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    await waitFor(() => expect(place()).toBeNull());
  });

  it("keeps the place of text sent while the board cannot be reached, so it never comes back as a draft", async () => {
    const { board, d } = setUp();
    const saved = board.put(TARGET, "Sent offline");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Sent offline"));
    board.away = true;
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() =>
      expect(
        JSON.parse(localStorage.getItem(`hylla:board-draft:${KEY}`) ?? "null"),
      ).toEqual({ base: null, synced: null, sent: saved.version }),
    );
  });

  it("opens the board's draft for each box it is moved to, a question's own included", async () => {
    const { board, d } = setUp();
    const card = "hylla.work@main/card/other";
    const first: DraftTarget = { card_id: card, question_id: "q-one" };
    const second: DraftTarget = { card_id: card, question_id: "q-two" };
    const elsewhere: DraftTarget = { card_id: "hylla.work@main/card/third" };
    board.put(first, "Answer one");
    board.put(second, "Answer two");
    board.put(elsewhere, "On the third card");
    const view = render(<Box client={d.client} target={first} />);
    await waitFor(() => expect(typed()).toBe("Answer one"));
    view.rerender(<Box client={d.client} target={second} />);
    await waitFor(() => expect(typed()).toBe("Answer two"));
    view.rerender(<Box client={d.client} target={elsewhere} />);
    await waitFor(() => expect(typed()).toBe("On the third card"));
  });

  it("opens a draft's picks and links whole, and saves nothing back over them", async () => {
    const { board, d } = setUp();
    const link: LinkRequest = {
      key: "plan",
      target: { kind: "card", id: "hylla.work@main/card/plan" },
    };
    board.put(TARGET, "With a link", ["planner"], [link]);
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("With a link"));
    expect(screen.getByTestId("to").textContent).toBe("planner");
    expect(screen.getByTestId("links").textContent).toBe(JSON.stringify(link));
    await act(() => new Promise((r) => setTimeout(r, 900)));
    expect(d.calls("hylla_draft_save")).toEqual([]);
    // Written on, the board's copy keeps the picks and the links.
    fireEvent.change(box(), { target: { value: "With a link, and more" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("With a link, and more"),
    );
    expect(board.read(TARGET)?.to).toEqual(["planner"]);
    expect(board.read(TARGET)?.links).toEqual([link]);
  });

  it("keeps this device's text over the board's when asked, though it never reached the board", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "The board's text");
    localStorage.setItem("hylla:field-draft:test-box", "Typed here");
    render(<Box client={d.client} />);
    await screen.findByRole("alert");
    fireEvent.click(
      screen.getByRole("button", { name: "Use the text in this box" }),
    );
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Typed here"));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("saves nothing while the other device's text is shown beside this one's", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "start");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("start"));
    board.put(TARGET, "Theirs");
    fireEvent.change(box(), { target: { value: "Mine" } });
    await screen.findByRole("alert");
    const saves = d.calls("hylla_draft_save").length;
    fireEvent.change(box(), { target: { value: "Mine, still writing" } });
    await act(() => new Promise((r) => setTimeout(r, 900)));
    expect(d.calls("hylla_draft_save")).toHaveLength(saves);
    expect(board.read(TARGET)?.text).toBe("Theirs");
  });

  it("keeps a box emptied just before a relaunch empty, and takes the board's copy away", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Half an answer" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("Half an answer"),
    );
    // Emptied, and the app gone before the board copy followed.
    fireEvent.change(box(), { target: { value: "" } });
    cleanup();
    render(<Box client={d.client} />);
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    expect(typed()).toBe("");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says the other device wrote on when the box is emptied over its newer text, which stays", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "start");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("start"));
    board.put(TARGET, "The phone kept writing");
    fireEvent.change(box(), { target: { value: "" } });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The phone kept writing");
    expect(board.read(TARGET)?.text).toBe("The phone kept writing");
  });

  it("offers to keep this device's text, or clear it, when the other device sent the draft meanwhile", async () => {
    const { board, d } = setUp();
    const read = board.put(TARGET, "start");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("start"));
    // Sent on the phone while the Mac writes on.
    board.answers().hylla_draft_clear({
      request: { ...TARGET, base: read.version },
    });
    fireEvent.change(box(), { target: { value: "start, and more" } });
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("sent or removed on another device");
    expect(typed()).toBe("start, and more");
    fireEvent.click(screen.getByRole("button", { name: "Keep it as a draft" }));
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("start, and more"),
    );
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("clears this device's box too when asked, as the other device sent it", async () => {
    const { board, d } = setUp();
    const read = board.put(TARGET, "start");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("start"));
    board.answers().hylla_draft_clear({
      request: { ...TARGET, base: read.version },
    });
    fireEvent.change(box(), { target: { value: "start, and more" } });
    await screen.findByRole("alert");
    fireEvent.click(screen.getByRole("button", { name: "Clear this box" }));
    await waitFor(() => expect(typed()).toBe(""));
    await act(() => new Promise((r) => setTimeout(r, 900)));
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("opens this device's copy while the board cannot be reached, then the board's once it can", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "Left on the phone");
    board.away = true;
    render(<Box client={d.client} />);
    await screen.findByText(/Saved on this device/);
    expect(typed()).toBe("");
    board.away = false;
    await waitFor(() => expect(typed()).toBe("Left on the phone"), {
      timeout: 6000,
    });
    expect(screen.queryByText(/Saved on this device/)).toBeNull();
  });

  it("removes a copy sent while the board could not be reached once it can, never as a draft", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "Sent on the train");
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Sent on the train"));
    board.away = true;
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await screen.findByText(/Saved on this device/);
    first.unmount();
    board.away = false;
    render(<Box client={d.client} />);
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    expect(typed()).toBe("");
  });

  it("opens the other device's newer text over a copy sent from here that never reached the board", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "Sent on the train");
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("Sent on the train"));
    board.away = true;
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await screen.findByText(/Saved on this device/);
    first.unmount();
    board.away = false;
    board.put(TARGET, "The phone wrote a new one");
    render(<Box client={d.client} />);
    await waitFor(() => expect(typed()).toBe("The phone wrote a new one"));
    expect(board.read(TARGET)?.text).toBe("The phone wrote a new one");
  });

  it("reads a kept place it cannot parse as none, keeping this device's text", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "The board's text");
    for (const kept of ["not json", "5", "null"]) {
      cleanup();
      localStorage.setItem("hylla:field-draft:test-box", "Typed here");
      localStorage.setItem(`hylla:board-draft:${KEY}`, kept);
      render(<Box client={d.client} />);
      // Typed here and never saved: both texts are shown, neither lost.
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain("The board's text");
      expect(typed()).toBe("Typed here");
    }
  });

  it("follows a save that was still on its way with one more, so the last words reach the board", async () => {
    const board = new DraftBoard();
    const answers = board.answers();
    let release: (() => void) | null = null;
    const d = desktop({
      ...answers,
      hylla_draft_save: (args) =>
        release === null && board.read(TARGET) === undefined
          ? new Promise((r) => {
              release = () => r(answers.hylla_draft_save(args));
            })
          : answers.hylla_draft_save(args),
    });
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "First words" } });
    await waitFor(() => expect(release).not.toBeNull());
    fireEvent.change(box(), { target: { value: "First words, then more" } });
    await act(() => new Promise((r) => setTimeout(r, 900)));
    (release as unknown as () => void)();
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("First words, then more"),
    );
  });

  it("saves at once, for a quit, what typing has not yet rested long enough to save", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Typed just before a quit" } });
    expect(d.calls("hylla_draft_save")).toHaveLength(0);
    await act(() => flushBoardDrafts());
    expect(board.read(TARGET)?.text).toBe("Typed just before a quit");
  });

  it("waits, for a quit, for a save on its way and the one it owes after", async () => {
    const board = new DraftBoard();
    const answers = board.answers();
    let release: (() => void) | null = null;
    const d = desktop({
      ...answers,
      hylla_draft_save: (args) =>
        release === null && board.read(TARGET) === undefined
          ? new Promise((r) => {
              release = () => r(answers.hylla_draft_save(args));
            })
          : answers.hylla_draft_save(args),
    });
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "First words" } });
    await waitFor(() => expect(release).not.toBeNull());
    fireEvent.change(box(), { target: { value: "First words, then more" } });
    let flushed = false;
    const flushing = flushBoardDrafts().then(() => {
      flushed = true;
    });
    await act(() => new Promise((r) => setTimeout(r, 0)));
    expect(flushed).toBe(false);
    (release as unknown as () => void)();
    await act(() => flushing);
    expect(board.read(TARGET)?.text).toBe("First words, then more");
  });

  it("a quit's flush says nothing is left once the board holds the words", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Words to keep" } });
    let left!: UnsavedDraft[];
    await act(async () => {
      left = await flushBoardDrafts();
    });
    expect(left).toEqual([]);
    expect(board.read(TARGET)?.text).toBe("Words to keep");
    expect(unsavedBoardDrafts()).toEqual([]);
  });

  it("a quit's flush on a board that cannot be reached names the box and why, and the words stay here", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    board.away = true;
    fireEvent.change(box(), { target: { value: "Typed with the board away" } });
    let left!: UnsavedDraft[];
    await act(async () => {
      left = await flushBoardDrafts();
    });
    expect(left).toEqual([
      {
        id: `${TARGET.card_id}|`,
        what: "A draft",
        // The client's own words for the failure follow the colon.
        why: expect.stringMatching(/^The board did not take it: \S/),
      },
    ]);
    expect(board.read(TARGET)).toBeUndefined();
    expect(typed()).toBe("Typed with the board away");
    // Each round tried once: an unreachable board costs no long wait.
    expect(d.calls("hylla_draft_save")).toHaveLength(3);
  });

  it("a quit's flush never writes over another device's newer draft, and says so", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "First words" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("First words"));
    // The other device writes on, and this one types before it hears.
    board.put(TARGET, "The other device's newer words");
    fireEvent.change(box(), { target: { value: "First words, then mine" } });
    let left!: UnsavedDraft[];
    await act(async () => {
      left = await flushBoardDrafts();
    });
    expect(board.read(TARGET)?.text).toBe("The other device's newer words");
    expect(typed()).toBe("First words, then mine");
    expect(left).toEqual([
      {
        id: `${TARGET.card_id}|`,
        what: "A draft",
        why: "It changed on another device. The board keeps the other device's text; yours was not written over it.",
      },
    ]);
  });

  it("a save whose answer never comes is named as unanswered, read at any moment", async () => {
    const board = new DraftBoard();
    const answers = board.answers();
    const d = desktop({
      ...answers,
      hylla_draft_save: () => new Promise(() => {}),
    });
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Its answer is lost" } });
    let ended = false;
    void flushBoardDrafts().then(() => {
      ended = true;
    });
    await waitFor(() => expect(d.calls("hylla_draft_save")).toHaveLength(1));
    await act(() => new Promise((r) => setTimeout(r, 0)));
    expect(ended).toBe(false);
    expect(unsavedBoardDrafts()).toEqual([
      {
        id: `${TARGET.card_id}|`,
        what: "A draft",
        why: "The board had not answered its save.",
      },
    ]);
  });

  it("a box that keeps nothing on the board, or holds no words, is never named", async () => {
    const { d } = setUp();
    render(<Box client={d.client} target={null as unknown as DraftTarget} />);
    fireEvent.change(box(), { target: { value: "Only on this device" } });
    expect(unsavedBoardDrafts()).toEqual([]);
  });

  it("says in plain words when the card was deleted, keeps the text, and stops trying", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Words for a card" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("Words for a card"),
    );
    // The card is deleted on another device while this one writes on.
    board.deleteCard();
    fireEvent.change(box(), { target: { value: "Words for a card, more" } });
    const notice = await screen.findByTestId("draft-card-gone");
    expect(notice.textContent).toBe(
      "This card was deleted, so nothing can be sent to it, and this draft is no longer kept on the board. Your words are still here: copy them before you leave.",
    );
    expect(notice.getAttribute("role")).toBe("status");
    expect(typed()).toBe("Words for a card, more");
    // No more tries, typing on or not.
    const tries = d.calls("hylla_draft_save").length;
    fireEvent.change(box(), {
      target: { value: "Words for a card, more still" },
    });
    await act(() => new Promise((r) => setTimeout(r, 3500)));
    expect(d.calls("hylla_draft_save")).toHaveLength(tries);
    expect(typed()).toBe("Words for a card, more still");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  }, 10_000);

  it("saves words typed while this device's drafts were closed, never an empty box over the board's copy", async () => {
    // The page says on the console that the drafts did not open.
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    onTestFinished(() => logged.mockRestore());
    const { board, d } = setUp();
    const view = stubDraftStorage();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Half an answer" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("Half an answer"),
    );
    // Emptied, and the app gone before the board copy followed: this device
    // keeps the box's place with the board, and no words.
    fireEvent.change(box(), { target: { value: "" } });
    cleanup();
    expect(await deviceDrafts().flush()).toEqual([]);

    // Relaunched with drafts that do not open at first, and no board.
    const later = new ClosedAtFirst();
    for (const [k, r] of view.recovery.records) later.records.set(k, r);
    later.epoch = view.recovery.epoch;
    const drafts = startDeviceDrafts(later, () => null, null);
    board.away = true;
    render(<Box client={d.client} />);
    await act(() => drafts.load());
    expect(drafts.loadStatus()).toBe("failed");
    fireEvent.change(box(), { target: { value: "Typed while closed" } });

    later.open = true;
    await act(() => drafts.retry());
    expect(typed()).toBe("Typed while closed");
    board.away = false;
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Typed while closed"),
      { timeout: 6000 },
    );
    expect(d.calls("hylla_draft_clear")).toHaveLength(0);
    expect(typed()).toBe("Typed while closed");
    expect(await drafts.flush()).toEqual([]);
    expect(later.body(fieldPlace(KEY).box)?.text).toBe("Typed while closed");
  }, 10_000);

  it("keeps this device's newer words once its drafts open, never the board's older copy shown while they were closed", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    onTestFinished(() => logged.mockRestore());
    const { board, d } = setUp();
    const view = stubDraftStorage();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "The board's words" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("The board's words"),
    );
    const read = board.read(TARGET)?.version;
    // Written on here with the board out of reach: this device keeps newer
    // words than the board, over the version the board still holds.
    board.away = true;
    fireEvent.change(box(), { target: { value: "This device's newer words" } });
    cleanup();
    expect(await deviceDrafts().flush()).toEqual([]);
    expect(view.recovery.body(fieldPlace(KEY).box)?.text).toBe(
      "This device's newer words",
    );

    // Relaunched with drafts that do not open at first, and the board there:
    // the box shows the board's copy meanwhile.
    const later = new ClosedAtFirst();
    for (const [k, r] of view.recovery.records) later.records.set(k, r);
    later.epoch = view.recovery.epoch;
    const drafts = startDeviceDrafts(later, () => null, null);
    board.away = false;
    render(<Box client={d.client} />);
    await act(() => drafts.load());
    expect(drafts.loadStatus()).toBe("failed");
    await waitFor(() => expect(typed()).toBe("The board's words"));
    // Long enough for a save typing would arm: none is made while closed.
    await act(() => new Promise((r) => setTimeout(r, 800)));
    expect(board.read(TARGET)?.version).toBe(read);

    later.open = true;
    await act(() => drafts.retry());
    await waitFor(() => expect(typed()).toBe("This device's newer words"));
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("This device's newer words"),
    );
    const saves = d.calls("hylla_draft_save");
    expect(
      (saves[saves.length - 1]?.request as { base?: string } | undefined)?.base,
    ).toBe(read);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(typed()).toBe("This device's newer words");
    expect(await drafts.flush()).toEqual([]);
    expect(later.body(fieldPlace(KEY).box)?.text).toBe(
      "This device's newer words",
    );
  }, 10_000);

  it("saves to the board words typed while this device's drafts never open, when the board holds no copy", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    onTestFinished(() => logged.mockRestore());
    const { board, d } = setUp();
    stubDraftStorage();
    // Drafts that do not open, and a board that holds nothing for this box:
    // the board is the only place these words can be kept.
    const closed = new ClosedAtFirst();
    const drafts = startDeviceDrafts(closed, () => null, null);
    render(<Box client={d.client} />);
    await act(() => drafts.load());
    expect(drafts.loadStatus()).toBe("failed");
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Kept on the board" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("Kept on the board"),
    );
  }, 10_000);
});

/** Drafts that cannot be opened until `open` is set, as a phone's at launch. */
class ClosedAtFirst extends MemoryRecoveryStore {
  open = false;
  override async recoveryLoad(): Promise<RecoveryLoaded> {
    if (!this.open) throw new Error("the recovery store has not opened yet");
    return super.recoveryLoad();
  }
}
