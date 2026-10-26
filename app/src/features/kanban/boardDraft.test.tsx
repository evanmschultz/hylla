// @vitest-environment jsdom

import { useFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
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
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DraftConflict, useBoardDraft } from "./boardDraft";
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
});
