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
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { DraftConflict } from "./boardDraftNotices";
import { desktop } from "./desktop.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

// Two devices on one card. The board's mark moves only when the board is
// written, as the desktop's does, never on every poll.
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
});

const TARGET = { card_id: "hylla.work@main/card/recheck" };

function Box({ client }: { client: HyllaClient }): ReactElement {
  const key = "recheck-mac";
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

function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

/**
 * The draft was sent elsewhere: the words stay here, and the clash says so,
 * so they are never sent a second time unknowingly.
 */
async function asked(words: string, timeout = 3000): Promise<void> {
  const clash = await screen.findByTestId("draft-clash", {}, { timeout });
  expect(clash.textContent).toContain(
    "This draft was sent or removed on the other device",
  );
  expect(box().value).toBe(words);
}

/**
 * A desktop whose mark moves only on a write; `failGets` and `failSaves` drop
 * that many draft reads or saves, `loseSaves` lands that many saves and loses
 * their answers, calling `afterLoss` as each lands, and `writes` counts
 * writes elsewhere on the board, such as an agent's comment.
 */
function twoDevices(start: string | null) {
  const board = new DraftBoard();
  if (start !== null) board.put(TARGET, start);
  const answers = board.answers();
  const state = {
    failGets: 0,
    failSaves: 0,
    loseSaves: 0,
    afterLoss: () => {},
    writes: 0,
  };
  const d = desktop({
    ...answers,
    hylla_kanban_board: () => emptyBoard(),
    hylla_kanban_board_mark: () => {
      if (board.away) throw new Error("the link to the computer is down");
      return {
        mark: `${board.read(TARGET)?.version ?? "none"}:${board.archived}:${board.gone}:${state.writes}`,
      };
    },
    hylla_draft_get: (args) => {
      if (state.failGets > 0) {
        state.failGets -= 1;
        throw new Error("the draft could not be read this once");
      }
      return answers.hylla_draft_get(args);
    },
    hylla_draft_save: (args) => {
      if (state.failSaves > 0) {
        state.failSaves -= 1;
        throw new Error("the draft could not be saved this once");
      }
      const out = answers.hylla_draft_save(args);
      if (state.loseSaves > 0) {
        state.loseSaves -= 1;
        // What happens elsewhere before this device can save again.
        state.afterLoss();
        throw new Error("the link to the computer is down");
      }
      return out;
    },
  });
  return { board, d, state };
}

function mount(client: HyllaClient) {
  return render(
    <>
      <Watch client={client} />
      <Box client={client} />
    </>,
  );
}

describe("two devices on one card, the mark moving only on writes", () => {
  it("control: sent elsewhere while this box rests, the words stay and the clash asks", async () => {
    const { board, d } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    board.deleteDraft(TARGET);
    await asked("Sent on the phone");
  });

  it("control: a newer save elsewhere while this box rests opens here, with no further write", async () => {
    const { board, d } = twoDevices("First words");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("First words"));
    board.put(TARGET, "Newer words from the phone");
    await waitFor(
      () => expect(box().value).toBe("Newer words from the phone"),
      { timeout: 3000 },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });

  it("sent elsewhere, then archived before this box hears: the sent words do not stay ready to send unknowingly", async () => {
    const { board, d } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    board.deleteDraft(TARGET);
    board.archived = true;
    await pause(1500);
    await asked("Sent on the phone");
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
  });

  it("sent elsewhere, archived, then unarchived: no archived notice stays, and the sent words go once cleared", async () => {
    const { board, d } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    board.deleteDraft(TARGET);
    board.archived = true;
    await pause(1000);
    board.archived = false;
    await pause(1500);
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
    await asked("Sent on the phone");
    fireEvent.click(screen.getByRole("button", { name: "Clear it here too" }));
    await waitFor(() => expect(box().value).toBe(""));
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
  });

  it("written on elsewhere, then archived before this box hears: the newer words open here", async () => {
    const { board, d } = twoDevices("First words");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("First words"));
    board.put(TARGET, "Newer words from the phone");
    board.archived = true;
    await waitFor(
      () => expect(box().value).toBe("Newer words from the phone"),
      { timeout: 3000 },
    );
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    // Nothing of this box's was refused, so no archive is said yet; words
    // typed now are, and it is said then.
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
    fireEvent.change(box(), {
      target: { value: "Newer words from the phone, and more" },
    });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    expect(box().value).toBe("Newer words from the phone, and more");
  });

  it("sent elsewhere and archived, its first question to the board lost: once asked again, the clash asks and no unsaved notice stays", async () => {
    const { board, d, state } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    state.failSaves = 1;
    board.deleteDraft(TARGET);
    board.archived = true;
    await screen.findByTestId("draft-unsaved", {}, { timeout: 3000 });
    // No board write follows: the lost question is asked again by itself.
    await asked("Sent on the phone", 5000);
    expect(screen.queryByTestId("draft-unsaved")).toBe(null);
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
  }, 10_000);

  it("refused as archived, the box emptied, then unarchived: the notice goes and the board's copy too", async () => {
    const { board, d } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Begun, and more" } });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    fireEvent.change(box(), { target: { value: "" } });
    await pause(800);
    board.archived = false;
    await waitFor(
      () => expect(screen.queryByTestId("draft-card-archived")).toBe(null),
      { timeout: 3000 },
    );
    expect(box().value).toBe("");
    expect(board.read(TARGET)).toBeUndefined();
    // The card takes words again, as typed, once the board is quiet: no
    // later board read is left to save them instead.
    await pause(600);
    fireEvent.change(box(), { target: { value: "Fresh words" } });
    await waitFor(() => expect(board.read(TARGET)?.text).toBe("Fresh words"), {
      timeout: 3000,
    });
  });

  it("refused as archived, typed back to what was saved, then sent elsewhere: the clash asks, and no archive is said", async () => {
    const { board, d } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Begun, and more" } });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    fireEvent.change(box(), { target: { value: "Begun" } });
    await pause(800);
    // The board removes a sent draft even from an archived card.
    board.deleteDraft(TARGET);
    await asked("Begun");
    expect(screen.queryByTestId("draft-card-archived")).toBe(null);
  });

  it("refused as archived, typed back to what was saved, and the board written meanwhile: the archive is still said", async () => {
    const { board, d, state } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Begun, and more" } });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    fireEvent.change(box(), { target: { value: "Begun" } });
    await pause(800);
    const saves = d.calls("hylla_draft_save").length;
    state.writes += 1;
    await waitFor(
      () => expect(d.calls("hylla_draft_save").length).toBeGreaterThan(saves),
      { timeout: 3000 },
    );
    await pause(400);
    expect(screen.getByTestId("draft-card-archived")).toBeTruthy();
    expect(box().value).toBe("Begun");
  });

  it("typed here, sent elsewhere, then archived: the typed words stay, the send elsewhere is said, and the archive too", async () => {
    const { board, d } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Begun, and more" } });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    board.deleteDraft(TARGET);
    const clash = await screen.findByTestId(
      "draft-clash",
      {},
      { timeout: 3000 },
    );
    expect(clash.textContent).toContain(
      "This draft was sent or removed on the other device",
    );
    expect(box().value).toBe("Begun, and more");
    expect(screen.getByTestId("draft-card-archived")).toBeTruthy();
  });

  it("refused as archived over this device's own save whose answer was lost: no clash, only the archive", async () => {
    const { board, d, state } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    state.loseSaves = 1;
    // Archived before this device can save again, so no later save takes
    // the landed words for its own first.
    state.afterLoss = () => {
      board.archived = true;
    };
    fireEvent.change(box(), { target: { value: "Begun, landed unanswered" } });
    await waitFor(() => expect(state.loseSaves).toBe(0), { timeout: 3000 });
    expect(board.read(TARGET)?.text).toBe("Begun, landed unanswered");
    fireEvent.change(box(), {
      target: { value: "Begun, landed unanswered, and more" },
    });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 5000 });
    expect(screen.queryByTestId("draft-clash")).toBe(null);
    // The board answered: nothing is waiting on it to be reached.
    expect(screen.queryByTestId("draft-unsaved")).toBe(null);
    expect(box().value).toBe("Begun, landed unanswered, and more");
  }, 10_000);

  for (const elsewhere of ["sent", "written on"] as const) {
    it(`its own save's answer lost, then ${elsewhere} elsewhere and archived: the clash says so, and the archive`, async () => {
      const { board, d, state } = twoDevices("Begun");
      mount(d.client);
      await waitFor(() => expect(box().value).toBe("Begun"));
      state.loseSaves = 1;
      state.afterLoss = () => {
        if (elsewhere === "sent") board.deleteDraft(TARGET);
        else board.put(TARGET, "The phone's newer words");
        board.archived = true;
      };
      fireEvent.change(box(), {
        target: { value: "Begun, landed unanswered" },
      });
      await waitFor(() => expect(state.loseSaves).toBe(0), { timeout: 3000 });
      fireEvent.change(box(), {
        target: { value: "Begun, landed unanswered, and more" },
      });
      const clash = await screen.findByTestId(
        "draft-clash",
        {},
        { timeout: 5000 },
      );
      expect(clash.textContent).toContain(
        elsewhere === "sent"
          ? "This draft was sent or removed on the other device"
          : "The phone's newer words",
      );
      expect(screen.getByTestId("draft-card-archived")).toBeTruthy();
      expect(box().value).toBe("Begun, landed unanswered, and more");
    }, 10_000);
  }

  it("refused as archived, typed back to what was saved, then unarchived: the notice goes", async () => {
    const { board, d } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.archived = true;
    fireEvent.change(box(), { target: { value: "Begun, and more" } });
    await screen.findByTestId("draft-card-archived", {}, { timeout: 3000 });
    fireEvent.change(box(), { target: { value: "Begun" } });
    await pause(800);
    board.archived = false;
    await waitFor(
      () => expect(screen.queryByTestId("draft-card-archived")).toBe(null),
      { timeout: 3000 },
    );
    expect(box().value).toBe("Begun");
    expect(board.read(TARGET)?.text).toBe("Begun");
  });

  it("a draft read that fails once after a send elsewhere is asked again", async () => {
    const { board, d, state } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    state.failGets = 1;
    board.deleteDraft(TARGET);
    await waitFor(() => expect(state.failGets).toBe(0), { timeout: 2000 });
    // No board write follows, so only the box's own retry asks again: within
    // its declared wait, and well before a second one.
    await asked("Sent on the phone", 5000);
  }, 10_000);

  it("a failed draft read that a later board read answers is not asked a third time", async () => {
    const { board, d, state } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    state.failGets = 1;
    board.deleteDraft(TARGET);
    await waitFor(() => expect(state.failGets).toBe(0), { timeout: 2000 });
    // A write elsewhere brings a board read before the retry is due.
    state.writes += 1;
    await asked("Sent on the phone", 2000);
    const gets = d.calls("hylla_draft_get").length;
    await pause(3500);
    expect(d.calls("hylla_draft_get")).toHaveLength(gets);
  }, 10_000);

  it("offline while the other device sends, then back: the clash asks", async () => {
    const { board, d } = twoDevices("Sent on the phone");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    board.away = true;
    // The other device's send lands on the desktop while this one is away.
    board.deleteDraft(TARGET);
    await pause(800);
    board.away = false;
    await asked("Sent on the phone");
  });

  it("typing offline while the other device sends: the words stay and the clash shows once back", async () => {
    const { board, d } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    board.away = true;
    fireEvent.change(box(), { target: { value: "Begun, typed offline" } });
    board.deleteDraft(TARGET);
    await pause(800);
    board.away = false;
    await screen.findByTestId("draft-clash", {}, { timeout: 5000 });
    expect(box().value).toBe("Begun, typed offline");
  }, 10_000);

  it("rapid open and close while the other device sends: the box opens with the clash, writing nothing back", async () => {
    const { board, d } = twoDevices("Sent on the phone");
    const view = mount(d.client);
    await waitFor(() => expect(box().value).toBe("Sent on the phone"));
    for (let i = 0; i < 4; i++) {
      view.rerender(<Watch client={d.client} />);
      if (i === 1) board.deleteDraft(TARGET);
      view.rerender(
        <>
          <Watch client={d.client} />
          <Box client={d.client} />
        </>,
      );
    }
    await asked("Sent on the phone");
    await pause(600);
    expect(board.read(TARGET)).toBeUndefined();
  });

  it("deleted while this device types: the words stay and nothing is sent", async () => {
    const { board, d } = twoDevices("Begun");
    mount(d.client);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Begun, and more" } });
    board.deleteCard();
    await waitFor(() =>
      expect(d.calls("hylla_draft_save").length).toBeGreaterThan(0),
    );
    await pause(800);
    expect(box().value).toBe("Begun, and more");
    expect(screen.queryByTestId("draft-clash")).toBe(null);
  });
});
