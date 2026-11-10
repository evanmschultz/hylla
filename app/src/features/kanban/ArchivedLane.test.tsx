// @vitest-environment jsdom

import type { KanbanArchivedPage, KanbanFreeCard } from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ArchivedLane } from "./ArchivedLane";
import { type Answer, desktop } from "./desktop.test-support";

const ID = (n: number) => `hylla.work@main/card/old-${n}`;

function archived(n: number): KanbanFreeCard {
  return {
    id: ID(n),
    title: `Old card ${n}`,
    column: "done",
    branch: null,
    body: "",
    version: `v${n}`,
    author: "orchestrator",
    created_seq: n,
    topped_seq: n,
    updated_seq: n,
    comments: [],
    questions: [],
    outcomes: [],
    archived: true,
    thread_held: false,
  };
}

/**
 * A lane of `n` archived cards the desktop pages two at a time, from where
 * the last page ended; a restore takes the card out of the lane.
 */
function laneDesktop(n = 5, more: Record<string, Answer> = {}) {
  const lane = Array.from({ length: n }, (_, i) => archived(i + 1));
  const d = desktop({
    hylla_kanban_archived: (args) => {
      const cursor = (args.request as { cursor: string | null }).cursor;
      const from =
        cursor === null ? 0 : lane.findIndex((c) => c.id === cursor) + 1;
      const cards = lane.slice(from, from + 2);
      const page: KanbanArchivedPage = {
        at: 9,
        cards,
        next:
          from + 2 < lane.length ? (cards[cards.length - 1]?.id ?? null) : null,
        total: lane.length,
      };
      return page;
    },
    hylla_card_restore: (args) => {
      const id = (args.request as { card_id: string }).card_id;
      lane.splice(
        lane.findIndex((c) => c.id === id),
        1,
      );
      return { card_id: id, version: "next" };
    },
    ...more,
  });
  return { ...d, lane };
}

function renderLane(
  d: ReturnType<typeof laneDesktop>,
  props: Partial<Parameters<typeof ArchivedLane>[0]> = {},
) {
  const said = {
    restored: vi.fn(),
    refused: vi.fn(),
    changed: vi.fn(),
  };
  const view = render(
    <ArchivedLane
      client={d.client}
      count={d.lane.length}
      onRestored={said.restored}
      onRefused={said.refused}
      onChanged={said.changed}
      {...props}
    />,
  );
  return { ...said, ...view };
}

const items = () =>
  within(screen.getByTestId("kanban-archived-list")).queryAllByRole("listitem");

describe("the Archived lane", () => {
  afterEach(() => {
    cleanup();
    clearMocks();
  });

  it("reads a page, says what is left, and reads the next on asking", async () => {
    const d = laneDesktop();
    renderLane(d);
    await waitFor(() => expect(items()).toHaveLength(2));
    expect(screen.getByRole("region", { name: "Archived" })).toBeTruthy();
    expect(screen.getByTestId("kanban-count-archived").textContent).toBe("5");
    fireEvent.click(screen.getByRole("button", { name: "Show more (3 left)" }));
    await waitFor(() => expect(items()).toHaveLength(4));
    fireEvent.click(screen.getByRole("button", { name: "Show more (1 left)" }));
    await waitFor(() => expect(items()).toHaveLength(5));
    expect(screen.queryByTestId("kanban-archived-more")).toBeNull();
    expect(d.calls("hylla_kanban_archived").map((a) => a.request)).toEqual([
      { cursor: null },
      { cursor: ID(2) },
      { cursor: ID(4) },
    ]);
  });

  it("restores a card by the version it showed, and says so", async () => {
    const d = laneDesktop();
    const said = renderLane(d);
    fireEvent.click(
      await screen.findByRole("button", { name: "Restore Old card 1" }),
    );
    await waitFor(() => expect(said.changed).toHaveBeenCalled());
    expect(d.calls("hylla_card_restore")).toEqual([
      { request: { card_id: ID(1), card_version: "v1" } },
    ]);
    expect(said.restored).toHaveBeenCalledWith(archived(1));
    expect(said.refused).not.toHaveBeenCalled();
    expect(screen.queryByText("Old card 1")).toBeNull();
  });

  // Ruled: a restore never sends the reader back to the first page.
  it("a restore deep in the lane keeps every page read, and reads none again", async () => {
    const d = laneDesktop();
    const said = renderLane(d);
    await waitFor(() => expect(items()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Show more (3 left)" }));
    await waitFor(() => expect(items()).toHaveLength(4));
    fireEvent.click(screen.getByRole("button", { name: "Restore Old card 3" }));
    await waitFor(() => expect(said.restored).toHaveBeenCalled());
    // The board read after it brings the lower count.
    said.rerender(
      <ArchivedLane
        client={d.client}
        count={d.lane.length}
        onRestored={said.restored}
        onRefused={said.refused}
        onChanged={said.changed}
      />,
    );
    await waitFor(() => expect(items()).toHaveLength(3));
    expect(
      items().map((li) => li.getAttribute("data-archived-card-id")),
    ).toEqual([ID(1), ID(2), ID(4)]);
    expect(
      screen.getByRole("button", { name: "Show more (1 left)" }),
    ).toBeTruthy();
    expect(d.calls("hylla_kanban_archived")).toHaveLength(2);
  });

  it("cards archived elsewhere come in at the top, and the pages read stay", async () => {
    const d = laneDesktop();
    const said = renderLane(d);
    await waitFor(() => expect(items()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Show more (3 left)" }));
    await waitFor(() => expect(items()).toHaveLength(4));
    d.lane.unshift(archived(9));
    said.rerender(
      <ArchivedLane
        client={d.client}
        count={d.lane.length}
        onRestored={said.restored}
        onRefused={said.refused}
        onChanged={said.changed}
      />,
    );
    await waitFor(() => expect(items()).toHaveLength(5));
    expect(items()[0].getAttribute("data-archived-card-id")).toBe(ID(9));
  });

  // More than a page archived elsewhere at once: the top read again ends
  // above the pages read before, and the cards between are still reached.
  it("more than a page archived elsewhere is all read, in order, with the count right", async () => {
    const d = laneDesktop();
    const said = renderLane(d);
    await waitFor(() => expect(items()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Show more (3 left)" }));
    await waitFor(() => expect(items()).toHaveLength(4));
    d.lane.unshift(archived(10));
    d.lane.unshift(archived(11));
    d.lane.unshift(archived(12));
    said.rerender(
      <ArchivedLane
        client={d.client}
        count={d.lane.length}
        onRestored={said.restored}
        onRefused={said.refused}
        onChanged={said.changed}
      />,
    );
    await waitFor(() => expect(items()).toHaveLength(6));
    expect(screen.getByTestId("kanban-count-archived").textContent).toBe("8");
    const order = () =>
      items().map((li) => li.getAttribute("data-archived-card-id"));
    expect(order()).toEqual([ID(12), ID(11), ID(1), ID(2), ID(3), ID(4)]);
    fireEvent.click(screen.getByRole("button", { name: "Show more (2 left)" }));
    await waitFor(() => expect(items()).toHaveLength(7));
    expect(order()).toEqual([
      ID(12),
      ID(11),
      ID(10),
      ID(1),
      ID(2),
      ID(3),
      ID(4),
    ]);
    fireEvent.click(screen.getByRole("button", { name: "Show more (1 left)" }));
    await waitFor(() => expect(items()).toHaveLength(8));
    expect(order()).toEqual(d.lane.map((c) => c.id));
    expect(screen.queryByTestId("kanban-archived-more")).toBeNull();
  });

  it("a refusal names the card by its title, never its stored id", async () => {
    const d = laneDesktop(2, {
      hylla_card_restore: () => {
        throw `another writer deleted it first, so card "${ID(1)}" was not changed; reload and try again`;
      },
      hylla_kanban_card: () => ({ card: null, free_card: null }),
    });
    const said = renderLane(d);
    fireEvent.click(
      await screen.findByRole("button", { name: "Restore Old card 1" }),
    );
    await waitFor(() => expect(said.refused).toHaveBeenCalled());
    const reason = said.refused.mock.calls[0][1] as string;
    expect(reason).toContain("“Old card 1”");
    expect(reason).not.toContain(ID(1));
    // Gone from the lane, as the desktop says it now is.
    await waitFor(() => expect(screen.queryByText("Old card 1")).toBeNull());
    expect(said.changed).toHaveBeenCalled();
  });

  it("with changes off, Restore and Show more say why and do nothing", async () => {
    const d = laneDesktop();
    render(
      <>
        <p id="off">Not connected.</p>
        <ArchivedLane
          client={d.client}
          count={5}
          off="off"
          onRestored={() => {}}
          onRefused={() => {}}
          onChanged={() => {}}
        />
      </>,
    );
    const restore = await screen.findByRole("button", {
      name: "Restore Old card 1",
    });
    expect((restore as HTMLButtonElement).disabled).toBe(true);
    expect(restore.getAttribute("aria-describedby")).toBe("off");
    const more = screen.getByTestId("kanban-archived-more");
    expect((more as HTMLButtonElement).disabled).toBe(true);
  });

  it("offline after pages were read: Show more stays, off, with its count", async () => {
    const d = laneDesktop();
    const lane = (off: string | null) => (
      <>
        <p id="off">Not connected.</p>
        <ArchivedLane
          client={d.client}
          count={5}
          off={off}
          onRestored={() => {}}
          onRefused={() => {}}
          onChanged={() => {}}
        />
      </>
    );
    const view = render(lane(null));
    await waitFor(() => expect(items()).toHaveLength(2));
    view.rerender(lane("off"));
    const more = screen.getByRole("button", { name: "Show more (3 left)" });
    expect((more as HTMLButtonElement).disabled).toBe(true);
    expect(more.getAttribute("aria-describedby")).toBe("off");
    fireEvent.click(more);
    expect(d.calls("hylla_kanban_archived")).toHaveLength(1);
    expect(screen.getByTestId("kanban-count-archived").textContent).toBe("5");
  });

  it("opened offline: no alert, Show more off with the whole count, and it reads the top once the link is back", async () => {
    let linked = false;
    // The phone's router refuses a desktop command while no link is up.
    const offline = laneDesktop(5, {
      hylla_kanban_archived: () => {
        if (!linked) throw new RemoteNotConnected("hylla_kanban_archived");
        return {
          at: 9,
          cards: [archived(1), archived(2)],
          next: ID(2),
          total: 5,
        } satisfies KanbanArchivedPage;
      },
    });
    const lane = (off: string | null) => (
      <>
        <p id="off">Not connected.</p>
        <ArchivedLane
          client={offline.client}
          count={5}
          off={off}
          onRestored={() => {}}
          onRefused={() => {}}
          onChanged={() => {}}
        />
      </>
    );
    const view = render(lane("off"));
    const more = await screen.findByRole("button", {
      name: "Show more (5 left)",
    });
    expect((more as HTMLButtonElement).disabled).toBe(true);
    expect(more.getAttribute("aria-describedby")).toBe("off");
    // The link's band says the desktop is away; the lane does not repeat it.
    expect(screen.queryByRole("alert")).toBeNull();

    linked = true;
    view.rerender(lane(null));
    fireEvent.click(screen.getByRole("button", { name: "Show more (5 left)" }));
    await waitFor(() => expect(items()).toHaveLength(2));
    expect(
      offline.calls("hylla_kanban_archived").map((a) => a.request),
    ).toEqual([{ cursor: null }, { cursor: null }]);
    expect(
      screen.getByRole("button", { name: "Show more (3 left)" }),
    ).toBeTruthy();
  });

  it("says a refused page as an error", async () => {
    const d = laneDesktop(2, {
      hylla_kanban_archived: () => {
        throw "No board sync setting is declared";
      },
    });
    renderLane(d);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "No board sync setting is declared",
    );
  });
});
