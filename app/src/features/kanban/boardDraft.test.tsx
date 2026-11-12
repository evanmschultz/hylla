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
  within,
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
  DraftConflict,
  flushBoardDrafts,
  type UnsavedDraft,
  unsavedBoardDrafts,
  useBoardDraft,
} from "./boardDraft";
import { DraftBoard } from "./boardDraft.test-support";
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
 * uses opens it (DL-738), with this device's own copy for offline writing.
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
    refusals: 0,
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

  it("says a refusal loudly as an error, and nothing about reaching the board", () => {
    render(
      <DraftConflict
        draft={state({
          unsaved: "the link is down",
          refused: {
            at: "save",
            reason: "the board said no",
            kind: null,
            held: true,
          },
        })}
      />,
    );
    expect(shown()).toEqual(["draft-refused"]);
    const notice = screen.getByTestId("draft-refused");
    expect(notice.getAttribute("role")).toBe("alert");
    expect(notice.getAttribute("data-tone")).toBe("error");
    expect(notice.textContent).toContain("the board said no");
    expect(notice.textContent).toContain("Your other devices do not have them");
  });

  // Each refused call leaves the words in a different place, so each is
  // said in its own words: one lead that says why and which call, then
  // where the words are. A refused read shows the box, so it speaks of
  // words only when the box holds some. The board's own words are never
  // among the lines shown: they wait behind "Show the detail".
  const RUN_STEP_WHY = "The board keeps no draft for a run's step";
  /** The board's words for a run's card, as `hylla_work` says them. */
  const RAW_RUN_STEP =
    "card hylla.work@main/card/realapp-draft-run:draft-refusal-step carries no board column; its column lives in its body";
  for (const [at, held, lines] of [
    [
      "save",
      true,
      [
        `${RUN_STEP_WHY}, so it did not save this draft.`,
        "Your words are still here, on this device only. Your other devices do not have them.",
      ],
    ],
    [
      "read",
      true,
      [
        `${RUN_STEP_WHY}, so it did not open its copy of this draft.`,
        "You see the words saved on this device. Another device may have newer words.",
      ],
    ],
    [
      "read",
      false,
      [
        `${RUN_STEP_WHY}, so it did not open its copy of this draft.`,
        "This device has no saved words for it. Another device may have some.",
      ],
    ],
    [
      "clear",
      false,
      [
        `${RUN_STEP_WHY}, so it did not remove this draft.`,
        "Your other devices may still show its old words.",
      ],
    ],
    [
      "sent",
      false,
      [
        `${RUN_STEP_WHY}, so it did not remove the draft of the words you sent.`,
        "Your other devices may still show it as a draft. Do not send it again.",
      ],
    ],
  ] as const) {
    it(`says a refused ${at}${held ? "" : " beside an empty box"} in words true to it`, () => {
      render(
        <DraftConflict
          draft={state({
            refused: { at, reason: RAW_RUN_STEP, kind: "run_card", held },
          })}
        />,
      );
      const notice = screen.getByTestId("draft-refused");
      expect(
        [...notice.querySelectorAll("p")].map((p) => p.textContent),
      ).toEqual([...lines]);
      const details = within(notice).getByText(RAW_RUN_STEP).closest("details");
      expect(details?.open).toBe(false);
      expect(screen.getAllByRole("alert")).toEqual([notice]);
    });
  }

  // One plain lead per kind the board names (`hylla_fe_api`'s
  // `DraftRefusalKind`); a kind this app does not know, or none, is said
  // plainly too.
  const SAVED_NOT = ", so it did not save this draft.";
  const PLAIN = "The board refused to save this draft.";
  for (const [kind, lead] of [
    ["run_card", `${RUN_STEP_WHY}${SAVED_NOT}`],
    [
      "not_on_board",
      `The board does not have this card or question now${SAVED_NOT}`,
    ],
    [
      "not_a_card",
      `The board keeps drafts only for cards, and this is not a card${SAVED_NOT}`,
    ],
    [
      "bad_id",
      `The board could not read which card or question this is for${SAVED_NOT}`,
    ],
    [
      "bad_version",
      `The board could not read which copy of this draft you have${SAVED_NOT}`,
    ],
    [
      "bad_draft",
      `The board could not tell what this draft is for${SAVED_NOT}`,
    ],
    ["too_long", `The board takes no draft this long${SAVED_NOT}`],
    [
      "bad_recipient",
      `The board could not tell who one of the names you picked is${SAVED_NOT}`,
    ],
    [
      "bad_link",
      `The board could not read one of the links in your words${SAVED_NOT}`,
    ],
    ["archived", `The board changes no draft on an archived card${SAVED_NOT}`],
    ["a_kind_from_a_newer_board", PLAIN],
    [null, PLAIN],
  ] as const) {
    it(`says a ${kind ?? "kindless"} refusal plainly, the board's own words only on request`, () => {
      const raw = `the board's own words for ${kind ?? "no kind"}: hylla.work@main/card/x`;
      render(
        <DraftConflict
          draft={state({
            refused: { at: "save", reason: raw, kind, held: true },
          })}
        />,
      );
      const notice = screen.getByTestId("draft-refused");
      const lines = [...notice.querySelectorAll("p")].map((p) => p.textContent);
      expect(lines).toEqual([
        lead,
        "Your words are still here, on this device only. Your other devices do not have them.",
      ]);
      expect(lines.join(" ")).not.toContain("hylla.work@");
      // The board's words are kept, shut, behind one control in the alert.
      const detail = within(notice).getByText(raw);
      const details = detail.closest("details");
      expect(details).not.toBe(null);
      expect(details?.open).toBe(false);
      expect(notice.contains(details)).toBe(true);
      fireEvent.click(within(notice).getByText("Show the detail"));
      expect(details?.open).toBe(true);
    });
  }

  it("on a deleted card, says the deletion alone, never a refusal beside it", () => {
    render(
      <DraftConflict
        draft={state({
          gone: true,
          refused: { at: "save", reason: "too long", kind: null, held: true },
        })}
      />,
    );
    expect(shown()).toEqual(["draft-card-gone"]);
    expect(screen.queryAllByRole("alert")).toEqual([]);
    expect(screen.getByTestId("draft-card-gone").textContent).toContain(
      "Your words are still here",
    );
  });
});

describe("a comment draft on the board (DL-738)", () => {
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
    expect(alert.textContent).toContain("changed on the other device");
    expect(alert.textContent).toContain("The phone's newer words");
    expect(typed()).toBe("The Mac's own words");
    expect(board.read(TARGET)?.text).toBe("The phone's newer words");
    expect(read.version).not.toBe(board.read(TARGET)?.version);
    // Keep mine: saved over what is there now.
    fireEvent.click(screen.getByRole("button", { name: "Keep my text" }));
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
      screen.getByRole("button", { name: "Use the other device's text" }),
    );
    expect(typed()).toBe("Theirs");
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

  it("empties a box whose draft another device sent, never bringing it back", async () => {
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
    await waitFor(() => expect(typed()).toBe(""));
    await act(() => new Promise((r) => setTimeout(r, 900)));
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
    fireEvent.click(screen.getByRole("button", { name: "Keep my text" }));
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
    expect(alert.textContent).toContain("sent or removed on the other device");
    expect(typed()).toBe("start, and more");
    fireEvent.click(screen.getByRole("button", { name: "Keep my text" }));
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
    fireEvent.click(screen.getByRole("button", { name: "Clear it here too" }));
    expect(typed()).toBe("");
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
      "This card was deleted, so this draft is no longer kept on the board. Your words are still here: copy them before you leave.",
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

  it("says loudly when the board refuses the words, keeps them, and never retries them as an unreached board", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    board.refusal = "this draft was refused for a reason the board names";
    fireEvent.change(box(), { target: { value: "Words the board refuses" } });
    const notice = await screen.findByTestId("draft-refused");
    expect(notice.getAttribute("role")).toBe("alert");
    expect(notice.textContent).toContain(
      "this draft was refused for a reason the board names",
    );
    // A board that answered was reached: nothing says otherwise.
    expect(screen.queryByTestId("draft-unsaved")).toBeNull();
    expect(screen.queryByText(/once the board can/)).toBeNull();
    expect(typed()).toBe("Words the board refuses");
    expect(board.read(TARGET)).toBeUndefined();
    // No retry loop: the same words are not tried again.
    const tries = d.calls("hylla_draft_save").length;
    await act(() => new Promise((r) => setTimeout(r, 3500)));
    expect(d.calls("hylla_draft_save")).toHaveLength(tries);
    expect(screen.getByTestId("draft-refused")).toBeTruthy();
    // New words are offered again; once taken, the refusal goes.
    board.refusal = null;
    fireEvent.change(box(), {
      target: { value: "Words the board refuses, then takes" },
    });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe(
        "Words the board refuses, then takes",
      ),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("draft-refused")).toBeNull(),
    );
  }, 10_000);

  it("says the kind the board names in plain words, its own words only on request", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    const raw =
      "card hylla.work@main/card/realapp-draft-run:draft-refusal-step carries no board column; its column lives in its body";
    board.refusal = raw;
    board.refusalKind = "run_card";
    fireEvent.change(box(), { target: { value: "Words on a run's card" } });
    const notice = await screen.findByTestId("draft-refused");
    const lines = [...notice.querySelectorAll("p")].map((p) => p.textContent);
    expect(lines).toEqual([
      "The board keeps no draft for a run's step, so it did not save this draft.",
      "Your words are still here, on this device only. Your other devices do not have them.",
    ]);
    const details = within(notice).getByText(raw).closest("details");
    expect(details?.open).toBe(false);
    fireEvent.click(within(notice).getByText("Show the detail"));
    expect(details?.open).toBe(true);
    expect(typed()).toBe("Words on a run's card");
  });

  it("says a refused read as a read, over a box this device holds nothing in", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "The board's words");
    board.readRefusal =
      "this draft cannot be read for a reason the board names";
    render(<Box client={d.client} />);
    const notice = await screen.findByTestId("draft-refused");
    expect(notice.textContent).toContain(
      "The board refused to open its copy of this draft.",
    );
    // The box is empty, so the notice speaks of no words shown in it.
    expect(notice.textContent).toContain(
      "This device has no saved words for it.",
    );
    expect(notice.textContent).not.toContain("You see the words");
    expect(notice.textContent).not.toContain("refused to save");
    expect(typed()).toBe("");
    // A refused read is never asked again.
    await act(() => new Promise((r) => setTimeout(r, 3500)));
    expect(d.calls("hylla_draft_get")).toHaveLength(1);
    expect(screen.queryByTestId("draft-unsaved")).toBeNull();
  }, 10_000);

  it("says a refused read as a read, and shows this device's words", async () => {
    const { board, d } = setUp();
    board.put(TARGET, "The board's words");
    board.readRefusal =
      "this draft cannot be read for a reason the board names";
    localStorage.setItem("hylla:field-draft:test-box", "Typed here");
    render(<Box client={d.client} />);
    const notice = await screen.findByTestId("draft-refused");
    expect(notice.textContent).toContain(
      "The board refused to open its copy of this draft.",
    );
    expect(notice.textContent).toContain(
      "You see the words saved on this device.",
    );
    expect(notice.textContent).not.toContain("no saved words");
    expect(typed()).toBe("Typed here");
  });

  it("says a refused removal after Send as sent words whose draft stays", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Words to send" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Words to send"));
    board.clearRefusal =
      "this draft cannot be removed for a reason the board names";
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
    });
    const notice = await screen.findByTestId("draft-refused");
    expect(notice.textContent).toContain(
      "Your words were sent, but the board refused to remove their draft.",
    );
    expect(notice.textContent).toContain(
      "Your other devices may still show it as a draft.",
    );
    expect(screen.getAllByRole("alert")).toEqual([notice]);
    // Still on the board: the refusal changed nothing there.
    expect(board.read(TARGET)?.text).toBe("Words to send");
    expect(screen.queryByTestId("draft-unsaved")).toBeNull();
  });

  // Data at risk: a removal the board keeps refusing must never hold back the
  // person's new words. Card draft-notice-priority-rare-edges-2026-11-06.
  it("saves new words typed after a refused removal, over the sent copy", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Words to send" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Words to send"));
    const sentVersion = board.read(TARGET)?.version;
    board.clearRefusal =
      "this draft cannot be removed for a reason the board names";
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
    });
    await screen.findByTestId("draft-refused");
    expect(d.calls("hylla_draft_clear")).toHaveLength(1);
    const savesBefore = d.calls("hylla_draft_save").length;
    fireEvent.change(box(), { target: { value: "New words after Send" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("New words after Send"),
    );
    // The removal was tried once more, and refused again.
    expect(d.calls("hylla_draft_clear")).toHaveLength(2);
    const saves = d.calls("hylla_draft_save").slice(savesBefore);
    expect(saves).toHaveLength(1);
    const req = saves[0]?.request as { text?: string; base?: string };
    expect(req.text).toBe("New words after Send");
    // Saved over the sent copy, which the new words now replace.
    expect(req.base).toBe(sentVersion);
    // No sent draft stays on the board, so no notice says one does.
    await waitFor(() =>
      expect(screen.queryByTestId("draft-refused")).toBeNull(),
    );
    expect(screen.queryAllByRole("alert")).toEqual([]);
    expect(typed()).toBe("New words after Send");
  });

  it("keeps saying the sent draft stays while new words cannot reach the board", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Words to send" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Words to send"));
    board.clearRefusal =
      "this draft cannot be removed for a reason the board names";
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
    });
    await screen.findByTestId("draft-refused");
    // The removal is refused again; the save of the new words is refused too.
    board.refusal = "this draft was refused for a reason the board names";
    fireEvent.change(box(), { target: { value: "New words after Send" } });
    await waitFor(() => expect(d.calls("hylla_draft_clear")).toHaveLength(2));
    await waitFor(() =>
      expect(screen.getByTestId("draft-refused").textContent).toContain(
        "The board refused to save this draft.",
      ),
    );
    // The sent copy is still there, untouched.
    expect(board.read(TARGET)?.text).toBe("Words to send");
    expect(typed()).toBe("New words after Send");
  });

  it("on a card deleted after a refused save, says the deletion alone", async () => {
    const { board, d } = setUp();
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    board.refusal = "this draft was refused for a reason the board names";
    fireEvent.change(box(), { target: { value: "Refused words" } });
    const refused = await screen.findByTestId("draft-refused");
    expect(refused.textContent).toContain(
      "The board refused to save this draft.",
    );
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    // Deleted on another device; the next change learns it.
    board.deleteCard();
    fireEvent.change(box(), { target: { value: "Refused words, more" } });
    await screen.findByTestId("draft-card-gone");
    expect(screen.queryByTestId("draft-refused")).toBeNull();
    expect(screen.queryAllByRole("alert")).toEqual([]);
    expect(typed()).toBe("Refused words, more");
  });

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
    const drafts = startDeviceDrafts(later, () => null);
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
    const drafts = startDeviceDrafts(later, () => null);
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
    const drafts = startDeviceDrafts(closed, () => null);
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
