// @vitest-environment jsdom

// A box closed, or moved to another target, while its save is on its way
// speaks to the board no more: a save that fails then is not tried again,
// so it never writes stale words over, or removes, what a box opened since
// keeps under the same key.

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
import { useBoardDraft } from "./boardDraft";
import { DraftBoard } from "./boardDraft.test-support";
import { DraftConflict } from "./boardDraftNotices";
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

const PLAN = { card_id: "hylla.work@main/card/plan" };
const OTHER = { card_id: "hylla.work@main/card/other" };
const DRAFT_COMMANDS = [
  "hylla_draft_get",
  "hylla_draft_save",
  "hylla_draft_clear",
];
/** Past a failed save's retry and the follow-up save after it. */
const PAST_EVERY_RETRY_MS = 10_000;

function Box({
  client,
  target,
  draftKey,
}: {
  client: HyllaClient;
  target: DraftTarget | null;
  draftKey: string;
}): ReactElement {
  const [text, setText] = useFieldDraft(draftKey);
  const [to, setTo] = useState<string[]>([]);
  const [links, setLinks] = useState<LinkRequest[]>([]);
  const draft = useBoardDraft({
    client,
    target,
    key: draftKey,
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

const box = () =>
  screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;

/** A desktop whose saves wait until the test fails them. */
function heldSaves(board: DraftBoard) {
  const answers = board.answers();
  const held: Array<{ fail: () => void }> = [];
  const d = desktop({
    ...answers,
    hylla_draft_save: () =>
      new Promise((_resolve, reject) =>
        held.push({ fail: () => reject("the link to the computer is down") }),
      ),
  });
  return { d, held };
}

/** Every draft call the desktop has had, by command. */
function draftCalls(d: ReturnType<typeof desktop>) {
  return Object.fromEntries(DRAFT_COMMANDS.map((c) => [c, d.calls(c).length]));
}

const meta = (key: string) => localStorage.getItem(`hylla:board-draft:${key}`);

describe("a box closed while its save is on its way", () => {
  it("makes no more calls and keeps its place unchanged once that save fails", async () => {
    const board = new DraftBoard();
    board.put(PLAN, "Begun");
    const { d, held } = heldSaves(board);
    const { unmount } = render(
      <Box client={d.client} target={PLAN} draftKey="closed-box" />,
    );
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Closed mid-save" } });
    await waitFor(() => expect(held).toHaveLength(1));
    unmount();
    const callsAtClose = draftCalls(d);
    const metaAtClose = meta("closed-box");
    vi.useFakeTimers();
    held[0]?.fail();
    await act(() => vi.advanceTimersByTimeAsync(PAST_EVERY_RETRY_MS));
    expect(draftCalls(d)).toEqual(callsAtClose);
    expect(meta("closed-box")).toBe(metaAtClose);
    expect(board.read(PLAN)?.text).toBe("Begun");
  });

  it("does not act on the target it moved to once the earlier target's save fails", async () => {
    const board = new DraftBoard();
    board.put(PLAN, "Begun");
    const { d, held } = heldSaves(board);
    const { rerender } = render(
      <Box client={d.client} target={PLAN} draftKey="plan-box" />,
    );
    await waitFor(() => expect(box().value).toBe("Begun"));
    fireEvent.change(box(), { target: { value: "Typed for the plan" } });
    await waitFor(() => expect(held).toHaveLength(1));
    // The box now shows another card, which keeps no draft.
    rerender(<Box client={d.client} target={OTHER} draftKey="other-box" />);
    await waitFor(() =>
      expect(
        d
          .calls("hylla_draft_get")
          .some(
            (a) =>
              (a.request as { card_id?: string }).card_id === OTHER.card_id,
          ),
      ).toBe(true),
    );
    await act(() => new Promise((r) => setTimeout(r, 0)));
    const callsAtMove = draftCalls(d);
    const planMeta = meta("plan-box");
    const otherMeta = meta("other-box");
    vi.useFakeTimers();
    held[0]?.fail();
    await act(() => vi.advanceTimersByTimeAsync(PAST_EVERY_RETRY_MS));
    expect(draftCalls(d)).toEqual(callsAtMove);
    expect(meta("plan-box")).toBe(planMeta);
    expect(meta("other-box")).toBe(otherMeta);
    expect(board.read(PLAN)?.text).toBe("Begun");
    expect(board.read(OTHER)).toBeUndefined();
  });
});
