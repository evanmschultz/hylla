import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./protocol-capture";

/**
 * The person's board control through the app's own client, on its HTTP arm,
 * against the real devserver: a place in the order, a pin, an edit with its
 * history, a kind and colour, an archive and restore, a column's whole life,
 * the Archived lane and a colour of the board's own. Each call is the real
 * route on the real stores, read back through the board the screen reads.
 *
 * The board is shared with every other spec, so this one makes its own card,
 * column and colour, puts the Archived lane back as it found it, and leaves the
 * column order alone.
 */
test.describe("board control client against the real backend", () => {
  test("every board-control call lands on the real board", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const stamp = `${testInfo.project.name}-${Date.now().toString(36)}`;
    const key = `e2e-control-${stamp}`;
    const title = `Board control ${stamp}`;
    // The card starts and ends in a column of its own, so no other spec's
    // cards change place while this one runs.
    const home = `e2e-home-${stamp}`.toLowerCase();
    const opened = await page.request.post(`${BACKEND_URL}/board_column`, {
      data: { op: "add", name: home },
    });
    expect(opened.ok(), `add ${home}: ${opened.status()}`).toBe(true);
    // The person's card: the orchestrator's own serve reads the shipped
    // columns only, so it could not make one in this test's column.
    const made = await page.request.post(`${BACKEND_URL}/card_create`, {
      data: {
        key,
        title,
        body: "Plain text.",
        column: home,
        to: ["orchestrator"],
      },
    });
    expect(made.ok(), `create ${key}: ${await made.text()}`).toBe(true);
    const card = (await made.json()) as { node_id: string };
    const column = `e2e-col-${stamp}`.toLowerCase();
    const colour = `e2e-${stamp}`.toLowerCase();

    await page.goto("/kanban.html");
    const result = await page.evaluate(
      async ({ backend, id, column, colour, home }) => {
        const clientModule = "/src/lib/hylla/client.ts";
        const mod = await import(clientModule);
        const client = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: backend },
        });
        type Card = {
          id: string;
          version: string;
          column: string;
          pinned?: boolean;
          title: string;
        };
        const read = async () => {
          const board = await client.kanbanBoard();
          // Archived cards ride the board only while the Archived lane shows.
          const all: Card[] = [
            ...board.free_cards,
            ...(board.archived_cards ?? []),
          ];
          const card = all.find((c) => c.id === id);
          if (!card) throw new Error(`no card ${id} on the board`);
          return { board, card };
        };
        const steps: Record<string, unknown> = {};

        // A column of its own, so no other spec's placement races this one.
        steps.added = await client.boardColumnChange({
          op: "add",
          name: column,
          label: "Checking",
        });
        let { card } = await read();
        steps.moved = await client.kanbanCardMove(id, card.version, column, 0);
        ({ card } = await read());
        steps.pinned = await client.kanbanCardPin(id, card.version, true);
        ({ card } = await read());
        steps.edited = await client.kanbanCardEdit(id, card.version, {
          title: `${card.title} (sharper)`,
        });
        ({ card } = await read());
        steps.styled = await client.kanbanCardStyle(id, card.version, {
          kind: "note",
          colour: "teal",
        });
        steps.history = await client.kanbanCardHistory(id);
        ({ card } = await read());
        const archived = await client.kanbanCardArchive(id, card.version);
        steps.archived = archived;
        // The Archived lane is one setting the parallel projects share, so
        // this spec reads it and never flips it. Hidden, the lane ships no
        // cards and says how many it holds; shown, it carries this one.
        const off = await client.kanbanBoard();
        const offCards: Card[] = off.archived_cards ?? [];
        steps.offBoard = {
          shown: off.archived_lane_shown ?? false,
          count: off.archived_count,
          cards: offCards.length,
          carried: offCards.some((c) => c.id === id),
          listed: off.free_cards.some((c: Card) => c.id === id),
        };
        steps.restored = await client.kanbanCardRestore(id, archived.version);
        steps.lane = await client.boardArchivedLaneSet(
          off.archived_lane_shown ?? false,
        );
        steps.renamed = await client.boardColumnChange({
          op: "rename",
          name: column,
          label: "Checked",
        });
        steps.hidden = await client.boardColumnChange({
          op: "hide",
          name: column,
          hidden: true,
        });
        await client.boardTagChange({ op: "add_colour", name: colour });
        steps.coloured = await client.boardColumnChange({
          op: "colour",
          name: column,
          colour,
        });
        // A column holding a card cannot go, so the card leaves first.
        ({ card } = await read());
        steps.left = await client.kanbanCardMove(id, card.version, home);
        steps.removed = await client.boardColumnChange({
          op: "remove",
          name: column,
        });
        await client.boardTagChange({ op: "remove_colour", name: colour });
        steps.after = (await read()).board;
        // The card goes, then its column.
        ({ card } = await read());
        // Every change above wrote a line in the card's history, never its
        // thread: the delete is given the thread the person is shown.
        const thread = (
          card as unknown as { comments: { id: string }[] }
        ).comments.map((c) => c.id);
        await client.kanbanCardDelete(id, card.version, thread);
        steps.homeRemoved = await client.boardColumnChange({
          op: "remove",
          name: home,
        });
        return steps;
      },
      { backend: BACKEND_URL, id: card.node_id, column, colour, home },
    );

    type Outcome = {
      column: string;
      pinned?: boolean;
      title?: string;
      kind?: string;
      colour?: string;
      archived: boolean;
    };
    type Column = {
      name: string;
      label?: string | null;
      hidden: boolean;
      colour?: string | null;
    };
    const named = (columns: unknown) =>
      (columns as Column[]).find((c) => c.name === column);
    expect((result.moved as Outcome).column).toBe(column);
    expect((result.pinned as Outcome).pinned).toBe(true);
    expect((result.edited as Outcome).title).toBe(`${title} (sharper)`);
    expect(result.styled as Outcome).toMatchObject({
      kind: "note",
      colour: "teal",
    });
    const history = result.history as { title: string | null }[];
    expect(history[0].title, "the first title stays in the history").toBe(
      title,
    );
    expect(history.at(-1)?.title).toBe(`${title} (sharper)`);
    expect((result.archived as Outcome).archived).toBe(true);
    const offBoard = result.offBoard as {
      shown: boolean;
      count: number;
      cards: number;
      carried: boolean;
      listed: boolean;
    };
    expect(offBoard.listed, "an archived card leaves the board").toBe(false);
    expect(offBoard.count, "the lane counts the card").toBeGreaterThan(0);
    if (offBoard.shown) {
      expect(offBoard.carried, "a shown lane carries the card").toBe(true);
    } else {
      expect(offBoard.cards, "a hidden lane ships no cards").toBe(0);
    }
    expect(result.restored as Outcome).toMatchObject({
      archived: false,
      column,
    });
    expect((result.left as Outcome).column).toBe(home);
    expect(named(result.added)?.label).toBe("Checking");
    expect(named(result.renamed)?.label).toBe("Checked");
    expect(named(result.hidden)?.hidden).toBe(true);
    expect(named(result.coloured)?.colour).toBe(colour);
    expect(named(result.removed)).toBeUndefined();
    const after = result.after as {
      columns: Column[];
      free_cards: { id: string; column: string; pinned: boolean }[];
    };
    expect(named(after.columns)).toBeUndefined();
    expect(after.free_cards.find((c) => c.id === card.node_id)).toMatchObject({
      column: home,
      pinned: true,
    });
    expect(
      (result.homeRemoved as Column[]).some((c) => c.name === home),
      "the card's own column is gone again",
    ).toBe(false);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * The lazy board on the real devserver: the light list carries no thread
   * texts, opening the card reads them, after that only what changed crosses,
   * a delete arrives by id, and the Archived lane is read in pages when it is
   * opened. The digest the reader checks is the desktop's own.
   */
  test("the board loads light, then only changes, and the thread on opening", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const stamp = `${testInfo.project.name}-${Date.now().toString(36)}`;
    const home = `e2e-lazy-${stamp}`.toLowerCase();
    const opened = await page.request.post(`${BACKEND_URL}/board_column`, {
      data: { op: "add", name: home },
    });
    expect(opened.ok(), `add ${home}: ${opened.status()}`).toBe(true);

    await page.goto("/kanban.html");
    const result = await page.evaluate(
      async ({ backend, home, stamp }) => {
        const clientModule = "/src/lib/hylla/client.ts";
        const syncModule = "/src/lib/boardSync.ts";
        const { createHyllaClient } = await import(clientModule);
        const { applyChanges, digestOf } = await import(syncModule);
        const client = createHyllaClient({
          transport: { kind: "http", baseUrl: backend },
        });
        const made = await client.kanbanCardCreate({
          key: `lazy-${stamp}`,
          title: `Lazy ${stamp}`,
          body: "",
          column: home,
          to: ["orchestrator"],
          attachments: [],
        });
        await client.kanbanCardComment(
          made.node_id,
          `lazy-note-${stamp}`,
          "Words only an open card shows.",
          ["orchestrator"],
          [],
        );
        const first = await client.kanbanBoardSince({ since: 0 });
        let copy = applyChanges(null, first);
        const listed = copy.free[made.node_id];
        const whole = (await client.kanbanCard(made.node_id)).free_card;
        // Nothing written to this card since: it does not come again. The
        // board is shared with specs running beside this one, so their
        // cards may.
        const quiet = await client.kanbanBoardSince({
          since: copy.at,
          store_id: copy.storeId,
          held: copy.held,
        });
        copy = applyChanges(copy, quiet);
        await client.kanbanCardDelete(
          made.node_id,
          whole.version,
          whole.comments.map((c: { id: string }) => c.id),
        );
        const gone = await client.kanbanBoardSince({
          since: copy.at,
          store_id: copy.storeId,
          held: copy.held,
        });
        copy = applyChanges(copy, gone);
        const decl = await client.boardSyncSettings();
        const archived = await client.kanbanArchived(null);
        return {
          firstWhole: first.since === 0,
          listedHeld: listed?.thread_held,
          listedBody: listed?.comments[0]?.body,
          openedHeld: whole.thread_held,
          openedBody: whole.comments[0]?.body,
          quietOurs: quiet.free_cards.some(
            (c: { id: string }) => c.id === made.node_id,
          ),
          quietWhole: quiet.since === 0,
          // Specs beside this one may delete their own cards meanwhile.
          removedOurs: gone.removed.includes(made.node_id),
          stillHeld: made.node_id in copy.free,
          digestsAgree: [
            digestOf(applyChanges(null, first)) === first.ids_digest,
            digestOf(copy) === gone.ids_digest,
          ],
          pollMs: decl.mark_poll_ms,
          archivedPage: {
            withinTotal: archived.cards.length <= archived.total,
            light: archived.cards.every(
              (c: { thread_held?: boolean; archived?: boolean }) =>
                c.thread_held === false && c.archived === true,
            ),
          },
          id: made.node_id,
        };
      },
      { backend: BACKEND_URL, home, stamp },
    );
    await page.request.post(`${BACKEND_URL}/board_column`, {
      data: { op: "remove", name: home },
    });

    expect(result).toMatchObject({
      firstWhole: true,
      listedHeld: false,
      listedBody: "",
      openedHeld: true,
      openedBody: "Words only an open card shows.",
      quietOurs: false,
      quietWhole: false,
      removedOurs: true,
      stillHeld: false,
      digestsAgree: [true, true],
      archivedPage: { withinTotal: true, light: true },
    });
    expect(result.pollMs).toBeGreaterThan(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
