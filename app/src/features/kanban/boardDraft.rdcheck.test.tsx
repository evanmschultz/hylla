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
  within,
} from "@testing-library/react";
import { type ReactElement, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useBoardDraft } from "./boardDraft";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { DraftConflict } from "./boardDraftNotices";
import { desktop } from "./desktop.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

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

/** One device's comment box; each device keeps its own copy under `name`. */
function Device({
  client,
  name,
}: {
  client: HyllaClient;
  name: string;
}): ReactElement {
  const key = `rdcheck-${name}`;
  const [text, setText, textSent] = useFieldDraft(key);
  const [to, setTo] = useState<string[]>([]);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const draft = useBoardDraft({
    client,
    target: TARGET,
    key,
    text,
    setText,
    to,
    setTo,
    links,
    setLinks,
  });
  return (
    <div data-testid={`device-${name}`}>
      <textarea
        aria-label={`Comment ${name}`}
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
        Send {name}
      </button>
      <DraftConflict draft={draft} />
    </div>
  );
}

/** The board's own reader, polling as the board page's does. */
function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 200);
  return null;
}

const box = (name: string) =>
  screen.getByRole("textbox", {
    name: `Comment ${name}`,
  }) as HTMLTextAreaElement;
const send = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name: `Send ${name}` }));
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

/** Saves taken at once, answered only when released. */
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

describe("round D check: send and save entropy", () => {
  for (const first of [false, true]) {
    it(`double Send while a save is on its way leaves nothing${first ? ", first draft" : ""}`, async () => {
      const board = new DraftBoard();
      if (!first) board.put(TARGET, "Begun");
      const { d, held } = slowSaves(board);
      render(<Device client={d.client} name="mac" />);
      if (first) {
        await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
      } else {
        await waitFor(() => expect(box("mac").value).toBe("Begun"));
      }
      fireEvent.change(box("mac"), { target: { value: "Pressed twice" } });
      await waitFor(() => expect(held).toHaveLength(1));
      send("mac");
      send("mac");
      await pause(50);
      for (const release of held.splice(0)) release();
      await pause(1500);
      for (const release of held.splice(0)) release();
      await pause(800);
      expect(board.read(TARGET)?.text).toBeUndefined();
      expect(box("mac").value).toBe("");
      expect(screen.queryByTestId("draft-clash")).toBe(null);
    });
  }

  for (const first of [false, true]) {
    it(`Send while a save is still on its way to the board (it lands later) leaves nothing${first ? ", first draft" : ""}`, async () => {
      const board = new DraftBoard();
      if (!first) board.put(TARGET, "Begun");
      const answers = board.answers();
      const held: Array<() => void> = [];
      // The board takes the save only when it is released, as a slow link
      // that has not yet delivered it does.
      const d = desktop({
        ...answers,
        hylla_draft_save: (args) =>
          new Promise((r) =>
            held.push(() => r(answers.hylla_draft_save(args))),
          ),
      });
      render(<Device client={d.client} name="mac" />);
      if (first) {
        await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
      } else {
        await waitFor(() => expect(box("mac").value).toBe("Begun"));
      }
      fireEvent.change(box("mac"), { target: { value: "Lands after Send" } });
      await waitFor(() => expect(held).toHaveLength(1));
      send("mac");
      await pause(300);
      for (const release of held.splice(0)) release();
      await pause(1500);
      for (const release of held.splice(0)) release();
      await pause(800);
      expect(board.read(TARGET)?.text).toBeUndefined();
      expect(box("mac").value).toBe("");
    });
  }

  it("Send pressed before the save went out (still waiting to type-rest) leaves nothing", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const d = desktop(board.answers());
    render(<Device client={d.client} name="mac" />);
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    fireEvent.change(box("mac"), {
      target: { value: "Begun and sent at once" },
    });
    send("mac");
    await pause(1500);
    expect(board.read(TARGET)?.text).toBeUndefined();
    expect(d.calls("hylla_draft_save")).toHaveLength(0);
  });

  for (const first of [false, true]) {
    it(`Send while a save is on its way, then offline, then reconnect, leaves nothing${first ? ", first draft" : ""}`, async () => {
      const board = new DraftBoard();
      if (!first) board.put(TARGET, "Begun");
      const { d, held } = slowSaves(board);
      render(<Device client={d.client} name="mac" />);
      if (first) {
        await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
      } else {
        await waitFor(() => expect(box("mac").value).toBe("Begun"));
      }
      fireEvent.change(box("mac"), { target: { value: "Sent, then offline" } });
      await waitFor(() => expect(held).toHaveLength(1));
      send("mac");
      board.away = true;
      for (const release of held.splice(0)) release();
      await pause(500);
      expect(board.read(TARGET)?.text).toBe("Sent, then offline");
      board.away = false;
      await waitFor(() => expect(board.read(TARGET)).toBeUndefined(), {
        timeout: 4500,
      });
      expect(box("mac").value).toBe("");
    }, 10_000);
  }

  it("Send after a stale answer keeps the other device's words on the board", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const d = desktop(board.answers());
    render(<Device client={d.client} name="mac" />);
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    board.put(TARGET, "The phone's words");
    fireEvent.change(box("mac"), { target: { value: "Mac's words" } });
    await screen.findByTestId("draft-clash", {}, { timeout: 2000 });
    send("mac");
    await pause(800);
    expect(board.read(TARGET)?.text).toBe("The phone's words");
  });

  it("a device already open keeps the sent words only as asked, never as a draft, once the other device sent them", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Words on both");
    const d = desktop({
      ...board.answers(),
      hylla_kanban_board: () => emptyBoard(),
    });
    render(
      <>
        <Watch client={d.client} />
        <Device client={d.client} name="mac" />
        <Device client={d.client} name="phone" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Words on both"));
    await waitFor(() => expect(box("phone").value).toBe("Words on both"));
    send("mac");
    await waitFor(() => expect(board.read(TARGET)).toBeUndefined());
    // The phone stays open on the card; it must not hold the sent words as a
    // draft, ready to send twice unknowingly: they stay, said as sent, and
    // nothing is written back.
    await pause(4000);
    const phone = within(screen.getByTestId("device-phone"));
    expect(phone.getByTestId("draft-clash").textContent).toContain(
      "This draft was sent or removed on the other device",
    );
    expect(box("phone").value).toBe("Words on both");
    expect(board.read(TARGET)).toBeUndefined();
    expect(box("mac").value).toBe("");
    fireEvent.click(phone.getByRole("button", { name: "Clear it here too" }));
    await waitFor(() => expect(box("phone").value).toBe(""));
  }, 10_000);

  it("the other device saves while this one sends: its words are kept, the sent ones go", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    // One desktop answers both devices (its IPC mock is global); only the
    // Mac's saves are slow.
    const answers = board.answers();
    const held: Array<() => void> = [];
    const d = desktop({
      ...answers,
      hylla_draft_save: (args) => {
        const out = answers.hylla_draft_save(args);
        const text = (args.request as Record<string, unknown>).text;
        if (typeof text !== "string" || !text.startsWith("Mac")) return out;
        return new Promise((r) => held.push(() => r(out)));
      },
    });
    const mac = { held };
    render(
      <>
        <Device client={d.client} name="mac" />
        <Device client={d.client} name="phone" />
      </>,
    );
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    await waitFor(() => expect(box("phone").value).toBe("Begun"));
    fireEvent.change(box("mac"), { target: { value: "Mac sends this" } });
    await waitFor(() => expect(mac.held).toHaveLength(1));
    send("mac");
    fireEvent.change(box("phone"), { target: { value: "Phone keeps this" } });
    await pause(900);
    for (const release of mac.held.splice(0)) release();
    await pause(1500);
    for (const release of mac.held.splice(0)) release();
    await pause(800);
    // The phone's words are never lost: in its box, and never replaced by the
    // sent words on the board.
    expect(box("phone").value).toBe("Phone keeps this");
    expect(board.read(TARGET)?.text).not.toBe("Mac sends this");
  }, 10_000);

  it("a card deleted while a save is on its way: the words stay, saves stop, the person is told", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowSaves(board);
    render(<Device client={d.client} name="mac" />);
    await waitFor(() => expect(box("mac").value).toBe("Begun"));
    fireEvent.change(box("mac"), { target: { value: "Typed as it went" } });
    await waitFor(() => expect(held).toHaveLength(1));
    board.deleteCard();
    for (const release of held.splice(0)) release();
    fireEvent.change(box("mac"), {
      target: { value: "Typed as it went, more" },
    });
    await waitFor(
      () => {
        for (const release of held.splice(0)) release();
        expect(screen.getByTestId("draft-card-gone")).toBeTruthy();
      },
      { timeout: 3000 },
    );
    const tries = d.calls("hylla_draft_save").length;
    await pause(3500);
    expect(d.calls("hylla_draft_save")).toHaveLength(tries);
    expect(box("mac").value).toBe("Typed as it went, more");
  }, 10_000);

  it("a card deleted while the person types: the words stay, saves stop, the person is told", async () => {
    const board = new DraftBoard();
    const d = desktop(board.answers());
    render(<Device client={d.client} name="mac" />);
    await waitFor(() => expect(d.calls("hylla_draft_get")).toHaveLength(1));
    fireEvent.change(box("mac"), { target: { value: "Ty" } });
    board.deleteCard();
    fireEvent.change(box("mac"), { target: { value: "Typed on a gone card" } });
    await screen.findByTestId("draft-card-gone", {}, { timeout: 3000 });
    const tries = d.calls("hylla_draft_save").length;
    fireEvent.change(box("mac"), {
      target: { value: "Typed on a gone card!" },
    });
    await pause(3500);
    expect(d.calls("hylla_draft_save")).toHaveLength(tries);
    expect(box("mac").value).toBe("Typed on a gone card!");
    expect(screen.queryByTestId("draft-unsaved")).toBe(null);
  }, 10_000);
});
