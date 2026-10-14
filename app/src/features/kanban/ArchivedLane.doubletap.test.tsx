// @vitest-environment jsdom

import type { KanbanArchivedPage, KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ArchivedLane } from "./ArchivedLane";
import { desktop } from "./desktop.test-support";

const ID = "hylla.work@main/card/old-1";

function archived(): KanbanFreeCard {
  return {
    id: ID,
    title: "Old card 1",
    column: "done",
    branch: null,
    body: "",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    archived: true,
    thread_held: false,
  };
}

// Found by the check on the phone: Put back tapped twice sent two restores,
// and the second was refused as "another writer restored it first", naming
// the card by its stored id, for the person's own tap.
describe("the Archived lane, tapped twice", () => {
  afterEach(() => {
    cleanup();
    clearMocks();
  });

  it("restores once, says no error, and is busy while the first is on its way", async () => {
    let restored = false;
    let finish: () => void = () => {};
    const d = desktop({
      hylla_kanban_archived: () =>
        ({
          at: 9,
          cards: [archived()],
          next: null,
          total: 1,
        }) as KanbanArchivedPage,
      hylla_card_restore: () =>
        new Promise((done, fail) => {
          finish = () => {
            if (restored)
              fail(
                `another writer restored it first, so card "${ID}" was not changed; reload and try again`,
              );
            restored = true;
            done({ card_id: ID, version: "v" });
          };
        }),
    });
    const onRestored = vi.fn();
    const onRefused = vi.fn();
    render(
      <ArchivedLane
        client={d.client}
        count={1}
        onRestored={onRestored}
        onRefused={onRefused}
        onChanged={() => {}}
      />,
    );
    const button = await screen.findByRole("button", {
      name: "Restore Old card 1",
    });
    fireEvent.click(button);
    fireEvent.click(button);
    await waitFor(() => expect(d.calls("hylla_card_restore")).toHaveLength(1));
    expect((button as HTMLButtonElement).disabled).toBe(true);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    finish();
    await waitFor(() => expect(onRestored).toHaveBeenCalledTimes(1));
    expect(d.calls("hylla_card_restore")).toHaveLength(1);
    expect(onRefused).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // Two taps landing before React draws the button busy: `disabled` has not
  // reached the DOM yet, so only the guard the handler reads itself can stop
  // the second restore.
  it("restores once when two taps land before the lane re-renders", async () => {
    const d = desktop({
      hylla_kanban_archived: () =>
        ({
          at: 9,
          cards: [archived()],
          next: null,
          total: 1,
        }) as KanbanArchivedPage,
      hylla_card_restore: () => ({ card_id: ID, version: "v2" }),
    });
    const onRestored = vi.fn();
    render(
      <ArchivedLane
        client={d.client}
        count={1}
        onRestored={onRestored}
        onRefused={() => {}}
        onChanged={() => {}}
      />,
    );
    const button = (await screen.findByRole("button", {
      name: "Restore Old card 1",
    })) as HTMLButtonElement;
    act(() => {
      // One act scope: React renders nothing until it closes.
      fireEvent.click(button);
      expect(button.disabled).toBe(false);
      fireEvent.click(button);
    });
    await waitFor(() => expect(onRestored).toHaveBeenCalledTimes(1));
    expect(d.calls("hylla_card_restore")).toHaveLength(1);
  });
});
