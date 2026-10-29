// @vitest-environment jsdom

// TEMPORARY reproducer for flake-boarddraft-entropy-lost-answer-2026-10-29.
// The first test is the entropy file's "after a relaunch while the save was
// on its way", verbatim. The second is the failing test, with one added
// wait: for the first test's unmounted box to act on this test's board.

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
import { DraftConflict, useBoardDraft } from "./boardDraft";
import { DraftBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";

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

describe("repro", () => {
  it("leaves no copy of the sent text after a relaunch while the save was on its way", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const { d, held } = slowSaves(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Sent, then the app quit" } });
    await waitFor(() => expect(held).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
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

  it("keeps the other device's words written over a save whose answer was lost", async () => {
    const board = new DraftBoard();
    board.put(TARGET, "Begun");
    const d = lostAnswers(board);
    render(<Box client={d.client} />);
    await waitFor(() => expect(box().value).toBe("Begun"));
    // ADDED: this test's box has sent nothing, yet a removal reaches this
    // test's desktop: the earlier test's unmounted box, retrying its save
    // once the client's 10 s IPC deadline failed it.
    await waitFor(
      () => expect(d.calls("hylla_draft_clear").length).toBeGreaterThan(0),
      { timeout: 15_000 },
    );
    console.log(
      "REPRO: clears before any send:",
      JSON.stringify(d.calls("hylla_draft_clear")),
      "board now:",
      JSON.stringify(board.read(TARGET) ?? null),
    );
    fireEvent.change(box(), { target: { value: "Begun, answer lost" } });
    await screen.findByTestId("draft-unsaved", {}, { timeout: 3000 });
    expect(board.read(TARGET)?.text).toBe("Begun, answer lost");
    board.put(TARGET, "The phone wrote over it");
    send();
    await waitFor(() => expect(box().value).toBe("The phone wrote over it"), {
      timeout: 3000,
    });
    expect(d.calls("hylla_draft_clear").length).toBeGreaterThan(0);
    expect(board.read(TARGET)?.text).toBe("The phone wrote over it");
  }, 30_000);
});
