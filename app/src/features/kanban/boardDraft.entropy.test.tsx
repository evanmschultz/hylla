// @vitest-environment jsdom

import { useFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, LinkRequest } from "@/lib/hylla";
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

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.useRealTimers();
});

const TARGET = { card_id: "hylla.work@main/card/plan" };
const KEY = "entropy-box";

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
      <DraftConflict draft={draft} />
    </div>
  );
}

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;

/**
 * A desktop that takes a save at once but answers it only when released, as
 * a slow link does: the board holds the new version before the device knows.
 */
function slowSaves(board: DraftBoard) {
  const answers = board.answers();
  const held: Array<() => void> = [];
  const d = desktop({
    ...answers,
    hylla_draft_save: (args) => {
      const out = answers.hylla_draft_save(args);
      return new Promise((r) => held.push(() => r(out)));
    },
  });
  return { d, held };
}

describe("a send pressed while a save is on its way (entropy)", () => {
  it("control: a send after the save came back leaves nothing on the board", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, then sent" } });
    await waitFor(() => expect(held).toHaveLength(1));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 200)));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await act(() => new Promise((r) => setTimeout(r, 1500)));
    expect(board.read(TARGET)?.text).toBeUndefined();
  });

  it("leaves no copy of the sent text on the board, over a version read before", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, and sent fast" } });
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await act(() => new Promise((r) => setTimeout(r, 100)));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 1500)));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 1500)));
    // The sent words must not stay on the board, where every other device
    // would open them as an unsent draft.
    expect(board.read(TARGET)?.text).toBeUndefined();
  });

  it("leaves no copy of the sent text on the board, for a first draft", async () => {
    const board = new DraftBoard();
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Sent fast" } });
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await act(() => new Promise((r) => setTimeout(r, 100)));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 1500)));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 1500)));
    expect(board.read(TARGET)?.text).toBeUndefined();
  });

  for (const first of [false, true]) {
    it(`leaves no copy of the sent text when the save's answer was lost on the way${first ? ", for a first draft" : ""}`, async () => {
      const board = new DraftBoard();
      if (!first) board.put(TARGET, "Begun");
      const answers = board.answers();
      // The board takes the save; its answer never comes back.
      const d = desktop({
        ...answers,
        hylla_draft_save: (args) => {
          answers.hylla_draft_save(args);
          throw "the link to the computer is down";
        },
      });
      render(<Box client={d.client} />);
      if (first) {
        await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
      } else {
        await waitFor(() => expect(box().value).toBe("Begun"));
      }
      fireEvent.change(box(), {
        target: { value: "Words whose save was lost" },
      });
      await waitFor(() => expect(d.calls("hylla_draft_save")).toHaveLength(1));
      await act(() => new Promise((r) => setTimeout(r, 50)));
      expect(board.read(TARGET)?.text).toBe("Words whose save was lost");
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await act(() => new Promise((r) => setTimeout(r, 300)));
      expect(board.read(TARGET)?.text).toBeUndefined();
      expect(box().value).toBe("");
    });
  }

  it("leaves no copy of the sent text after a relaunch while the save was on its way", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Sent, then the app quit" } });
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    // The app quits before the save's answer comes back.
    cleanup();
    expect(board.read(TARGET)?.text).toBe("Sent, then the app quit");
    const again = desktop(board.answers());
    render(<Box client={again.client} />);
    await waitFor(() =>
      expect(again.calls("hylla_draft_clear").length).toBeGreaterThan(0),
    );
    await act(() => new Promise((r) => setTimeout(r, 300)));
    expect(board.read(TARGET)?.text).toBeUndefined();
    expect(box().value).toBe("");
  });

  it("keeps what another device wrote while the send was on its way", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, sent from here" } });
    await waitFor(() => expect(held).toHaveLength(1));
    // The phone writes on after this device's save landed.
    board.put(TARGET, "The phone's own words");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 300)));
    expect(board.read(TARGET)?.text).toBe("The phone's own words");
    expect(box().value).toBe("The phone's own words");
  });

  it("sends a second message typed after the first was sent while its save was on its way", async () => {
    const board = new DraftBoard();
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "First, sent fast" } });
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    fireEvent.change(box(), { target: { value: "Then more words" } });
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 1000)));
    for (const release of held.splice(0)) release();
    await act(() => new Promise((r) => setTimeout(r, 300)));
    // The words typed after the send are a draft, kept on the board.
    expect(board.read(TARGET)?.text).toBe("Then more words");
  });
});

/** A desktop whose removals are answered only when released, as read then. */
function slowClears(board: DraftBoard) {
  const answers = board.answers();
  const held: Array<() => void> = [];
  const d = desktop({
    ...answers,
    hylla_draft_clear: (args) =>
      new Promise((r) => held.push(() => r(answers.hylla_draft_clear(args)))),
  });
  return { d, held };
}

/** A desktop whose saves reach the board while their answer is lost. */
function lostAnswers(board: DraftBoard) {
  const answers = board.answers();
  return desktop({
    ...answers,
    hylla_draft_save: (args) => {
      answers.hylla_draft_save(args);
      throw "the link to the computer is down";
    },
  });
}

const send = () =>
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

describe("a save whose answer was lost (entropy)", () => {
  it("takes its own landed words for its own, saving on over them with no clash", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const answers = board.answers();
    let saves = 0;
    const d = desktop({
      ...answers,
      hylla_draft_save: (args) => {
        const out = answers.hylla_draft_save(args);
        saves += 1;
        if (saves === 1) throw "the link to the computer is down";
        return out;
      },
    });
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, answer lost" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("Begun, answer lost"),
    );
    await pause(50);
    fireEvent.change(box(), {
      target: { value: "Begun, answer lost, then more" },
    });
    await waitFor(
      () =>
        expect(board.read(TARGET)?.text).toBe("Begun, answer lost, then more"),
      { timeout: 3000 },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(box().value).toBe("Begun, answer lost, then more");
  });

  // A quit that stops waiting for a save's answer: the board took the words,
  // the page never heard. The box opened after the relaunch must know them
  // for its own, never show them as another device's.
  it("opens its own landed words as its own after a relaunch, with no clash", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const answers = board.answers();
    const d = desktop({
      ...answers,
      hylla_draft_save: (args) => {
        answers.hylla_draft_save(args);
        return new Promise(() => {});
      },
    });
    const first = render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, then the quit" } });
    await waitFor(() =>
      expect(board.read(TARGET)?.text).toBe("Begun, then the quit"),
    );
    first.unmount();
    const again = desktop(answers);
    render(<Box client={again.client} />);
    await waitFor(() => expect(again.calls("hylla_draft_get")).toHaveLength(1));
    await pause(700);
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    expect(box().value).toBe("Begun, then the quit");
    expect(board.read(TARGET)?.text).toBe("Begun, then the quit");
    // Words typed after it save on over it.
    fireEvent.change(box(), {
      target: { value: "Begun, then the quit, more" },
    });
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Begun, then the quit, more"),
      { timeout: 3000 },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  for (const phone of ["writes on", "sends it"] as const) {
    it(`never takes the other device's change for its own when the phone ${phone} after the lost answer`, async () => {
      const board = new DraftBoard();
      board.put(TARGET, "Begun");
      const answers = board.answers();
      let saves = 0;
      const d = desktop({
        ...answers,
        hylla_draft_save: (args) => {
          const out = answers.hylla_draft_save(args);
          saves += 1;
          if (saves === 1) throw "the link to the computer is down";
          return out;
        },
      });
      render(<Box client={d.client} />);
      await waitFor(() => expect(box().value).toBe("Begun"));
      fireEvent.change(box(), { target: { value: "Mine, answer lost" } });
      await waitFor(() =>
        expect(board.read(TARGET)?.text).toBe("Mine, answer lost"),
      );
      await pause(50);
      if (phone === "writes on") board.put(TARGET, "The phone's words");
      else board.deleteDraft(TARGET);
      fireEvent.change(box(), { target: { value: "Mine, then more" } });
      const clash = await screen.findByTestId(
        "draft-clash",
        {},
        { timeout: 3000 },
      );
      expect(clash.textContent).toContain(
        phone === "writes on"
          ? "The phone's words"
          : "This draft was sent or removed on the other device",
      );
      expect(box().value).toBe("Mine, then more");
      expect(board.read(TARGET)?.text).toBe(
        phone === "writes on" ? "The phone's words" : undefined,
      );
    });
  }
});

describe("a send's removal over time (entropy)", () => {
  it("removes the sent copy by itself once the link is back, with nothing more typed", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const d = desktop(board.answers());
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.away = true;
    send();
    await pause(100);
    board.away = false;
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined(), {
      timeout: 4500,
    });
  }, 10_000);

  it("saves words typed while the send's removal is on its way", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowClears(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    send();
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Typed while it went" } });
    // The save comes due while the removal still holds the line.
    await pause(800);
    for (const release of held.splice(0)) release();
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Typed while it went"),
      { timeout: 3000 },
    );
  });

  it("leaves no first draft sent before a relaunch, and saves what is typed after it", async () => {
    const board = new DraftBoard();
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "First, then the app quit" } });
    await waitFor(() => expect(held).toHaveLength(1));
    send();
    cleanup();
    expect(board.read(TARGET)?.text).toBe("First, then the app quit");
    const again = desktop(board.answers());
    render(<Box client={again.client} />);
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    await pause(100);
    expect(box().value).toBe("");
    fireEvent.change(box(), { target: { value: "Fresh words" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Fresh words"));
  });
});

describe("a draft whose card is gone, moved from (entropy)", () => {
  function Moving({
    client,
    target,
  }: {
    client: HyllaClient;
    target: typeof TARGET;
  }): ReactElement {
    const [text, setText] = useFieldDraft(`${KEY}-${target.card_id}`);
    const [to, setTo] = useState<string[]>([]);
    const [links, setLinks] = useState<LinkRequest[]>([]);
    const draft = useBoardDraft({
      client,
      target,
      key: `${KEY}-${target.card_id}`,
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
        <DraftConflict draft={draft} />
      </div>
    );
  }

  it("says the card is gone only for the card that went", async () => {
    const board = new DraftBoard();
    const d = desktop(board.answers());
    const { rerender } = render(<Moving client={d.client} target={TARGET} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    board.gone = true;
    fireEvent.change(box(), { target: { value: "On the card that went" } });
    await screen.findByTestId("draft-card-gone");
    board.gone = false;
    const OTHER = { card_id: "hylla.work@main/card/other" };
    rerender(<Moving client={d.client} target={OTHER} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(2));
    expect(screen.queryByTestId("draft-card-gone")).toBe(null);
    fireEvent.change(box(), { target: { value: "On the card still here" } });
    await waitFor(() =>
      expect(board.read(OTHER)?.text).toBe("On the card still here"),
    );
  });
});

describe("another device's words meet a send (entropy)", () => {
  it("takes the other device's words into the emptied box when it wrote on before the send's removal", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowClears(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    send();
    await waitFor(() => expect(held).toHaveLength(1));
    board.put(TARGET, "The phone's own words");
    for (const release of held.splice(0)) release();
    await pause(100);
    expect(board.read(TARGET)?.text).toBe("The phone's own words");
    expect(box().value).toBe("The phone's own words");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("takes the other device's words into a box holding only spaces after the send", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowClears(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    send();
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "   " } });
    board.put(TARGET, "The phone's own words");
    for (const release of held.splice(0)) release();
    await pause(100);
    expect(box().value).toBe("The phone's own words");
  });

  it("shows the other device's words beside new words typed after the send, losing neither", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowClears(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    send();
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "New words from here" } });
    board.put(TARGET, "The phone's own words");
    for (const release of held.splice(0)) release();
    await pause(100);
    const clash = await screen.findByTestId("draft-clash");
    expect(clash.textContent).toContain(
      "This draft changed on the other device",
    );
    expect(clash.textContent).toContain("The phone's own words");
    expect(box().value).toBe("New words from here");
    expect(board.read(TARGET)?.text).toBe("The phone's own words");
  });

  it("keeps the other device's words written over a save whose answer was lost", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const d = lostAnswers(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, answer lost" } });
    // The save landed, and its answer is known lost.
    await screen.findByTestId("draft-unsaved", {}, { timeout: 3000 });
    expect(board.read(TARGET)?.text).toBe("Begun, answer lost");
    board.put(TARGET, "The phone wrote over it");
    send();
    // The send's removal is refused over the phone's words, and the box,
    // emptied by the send, takes them: the end of the send's work.
    await waitFor(() => expect(box().value).toBe("The phone wrote over it"), {
      timeout: 3000,
    });
    expect(d.calls("hylla_draft_clear").length).toBeGreaterThan(0);
    expect(board.read(TARGET)?.text).toBe("The phone wrote over it");
  });

  it("keeps the other device's first draft when this device's first save was refused and its answer lost", async () => {
    const board = new DraftBoard();
    const d = lostAnswers(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    board.put(TARGET, "The phone's first draft");
    fireEvent.change(box(), { target: { value: "Mine, refused unseen" } });
    await screen.findByTestId("draft-unsaved", {}, { timeout: 3000 });
    send();
    // The send's work ends once it has asked the board whose words are
    // there, and found the phone's: the notice of the lost answer goes.
    await waitFor(
      () => expect(screen.queryByTestId("draft-unsaved")).toBe(null),
      { timeout: 3000 },
    );
    expect(d.calls("hylla_draft_get")).toHaveLength(2);
    expect(d.calls("hylla_draft_clear")).toHaveLength(0);
    expect(board.read(TARGET)?.text).toBe("The phone's first draft");
  });

  it("says nothing is wrong once a send finds nothing left to remove after a save that never landed", async () => {
    const board = new DraftBoard();
    const answers = board.answers();
    const d = desktop({
      ...answers,
      hylla_draft_save: () => {
        throw "the link to the computer is down";
      },
    });
    render(<Box client={d.client} />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box(), { target: { value: "Never reached the board" } });
    await screen.findByTestId("draft-unsaved");
    send();
    await waitFor(
      () => expect(screen.queryByTestId("draft-unsaved")).toBe(null),
      { timeout: 3000 },
    );
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("saves words typed after a send whose removal waited for the link", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const d = desktop(board.answers());
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.away = true;
    send();
    await pause(100);
    board.away = false;
    fireEvent.change(box(), { target: { value: "Written after the send" } });
    await waitFor(
      () => expect(board.read(TARGET)?.text).toBe("Written after the send"),
      { timeout: 3000 },
    );
  });
});
