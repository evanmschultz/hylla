// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  installedDeviceDrafts,
  readFieldDraft,
  useFieldDraft,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import type { HyllaClient, LinkRequest } from "@/lib/hylla";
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
import { afterEach, describe, expect, it, vi } from "vitest";
import { useBoardDraft } from "./boardDraft";
import { DraftBoard, emptyBoard } from "./boardDraft.test-support";
import { desktop } from "./desktop.test-support";
import { keptBefore, SHUT } from "./shutStore.test-support";
import { useKanbanBoard } from "./useKanbanBoard";

// Hylla's own client and board reader run for real; the desktop answers
// through Tauri's IPC mock, its draft store kept by `DraftBoard`.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

afterEach(() => {
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
});

/**
 * A box sent while this device's drafts are shut: the board's copy of the
 * sent words goes, and they never come back into the box as a draft, not on
 * a board read and not once the drafts open.
 */

const TARGET = { card_id: "hylla.work@main/card/shut-send" };
const KEY = fieldDraftKey("board-comment", TARGET.card_id);

/** This device's comment box, open on the card. */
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
          void draft.sent();
          setText("");
        }}
      >
        Send
      </button>
    </div>
  );
}

/** The board's own reader, polling as the board page's does. */
function Watch({ client }: { client: HyllaClient }): null {
  useKanbanBoard(client, 150);
  return null;
}

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
const pause = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));

/** The box open with the board's reader beside it, the board's copy saved. */
async function typedAndSaved(board: DraftBoard) {
  const d = desktop({
    ...board.answers(),
    hylla_kanban_board: () => emptyBoard(),
  });
  render(
    <>
      <Watch client={d.client} />
      <Box client={d.client} />
    </>,
  );
  await waitFor(() =>
    expect(d.calls("hylla_draft_get").length).toBeGreaterThan(0),
  );
  fireEvent.change(box(), { target: { value: "Hello" } });
  await waitFor(() => expect(board.read(TARGET)?.text).toBe("Hello"), {
    timeout: 3000,
  });
  return d;
}

for (const [state, shut] of SHUT) {
  describe(`a comment sent while the drafts ${state === "still opening" ? "are still opening" : "did not open"}`, () => {
    it("takes the board's copy away, and the box stays empty on board reads and once the drafts open", async () => {
      const open = await shut(await keptBefore(() => {}));
      const board = new DraftBoard();
      await typedAndSaved(board);
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await pause(800);
      expect(box().value).toBe("");
      expect(board.read(TARGET)).toBeUndefined();
      await open();
      await pause(800);
      expect(box().value).toBe("");
      expect(board.read(TARGET)).toBeUndefined();
    });

    it("never offers the sent words again, and keeps the words kept from before", async () => {
      const open = await shut(
        await keptBefore(() => writeFieldDraft(KEY, "Written last week")),
      );
      const board = new DraftBoard();
      await typedAndSaved(board);
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await pause(800);
      expect(box().value).toBe("");
      expect(board.read(TARGET)).toBeUndefined();
      await open();
      await pause(800);
      expect(box().value).not.toContain("Hello");
      expect(board.read(TARGET)?.text ?? "").not.toContain("Hello");
      const kept = [
        readFieldDraft(KEY),
        ...(asidesOf(installedDeviceDrafts(), TARGET.card_id) ?? []).map(
          (a) => a.text,
        ),
      ];
      expect(kept).toContain("Written last week");
    });

    it("takes away a board copy it took in while shut, once its words are sent", async () => {
      const board = new DraftBoard();
      const first = board.put(TARGET, "Begun on the phone");
      const open = await shut(await keptBefore(() => {}));
      const d = desktop({
        ...board.answers(),
        hylla_kanban_board: () => emptyBoard(),
      });
      render(
        <>
          <Watch client={d.client} />
          <Box client={d.client} />
        </>,
      );
      await waitFor(() => expect(box().value).toBe("Begun on the phone"));
      fireEvent.change(box(), {
        target: { value: "Begun on the phone, ended here" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await pause(800);
      expect(box().value).toBe("");
      expect(board.read(TARGET)).toBeUndefined();
      expect(d.calls("hylla_draft_clear")).toEqual([
        { request: { ...TARGET, base: first.version } },
      ]);
      await open();
      await pause(800);
      expect(box().value).toBe("");
      expect(board.read(TARGET)).toBeUndefined();
    });
  });
}
