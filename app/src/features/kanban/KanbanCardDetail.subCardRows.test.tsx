// @vitest-environment jsdom
/**
 * A card with many sub-cards draws each row once as it opens, and a draw of
 * the card that changed none of them draws no row again: a board read or a
 * keystroke in the reply box draws the whole card, so a row drawn on each of
 * those draws makes typing on a large card slow. The bound is a count of rows
 * drawn, never a time.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  createHyllaClient,
  type KanbanColumn,
  type KanbanFreeCard,
  type KanbanTag,
} from "@/lib/hylla";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DraftBoard } from "./boardDraft.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// Counts each sub-card row drawn. The real row still draws.
const drawn = vi.hoisted(() => ({ rows: [] as string[] }));
vi.mock("./SubCardRow", async (original) => {
  const real = await original<typeof import("./SubCardRow")>();
  return {
    ...real,
    SubCardRow: (props: Parameters<typeof real.SubCardRow>[0]) => {
      drawn.rows.push(props.card.id);
      return real.SubCardRow(props);
    },
  };
});

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  drawn.rows = [];
  mockWindows("main");
  const drafts = new DraftBoard().answers();
  mockIPC(
    (cmd, args) => {
      if (cmd === "hylla_card_move") return move.answer();
      const draft = drafts[cmd];
      if (draft !== undefined) return draft(args as Record<string, unknown>);
      throw `the test's desktop has no ${cmd}`;
    },
    { shouldMockEvents: true },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

const COLUMNS: KanbanColumn[] = [
  { name: "ready", label: "Ready", position: 0 },
  { name: "done", label: "Done", position: 1 },
];
const KINDS: KanbanTag[] = [{ name: "bug", label: "Bug", colour: null }];

const card = (
  key: string,
  column: string,
  parent?: string,
): KanbanFreeCard => ({
  id: `hylla.work@main/card/${key}`,
  title: `Card ${key}`,
  column,
  branch: null,
  body: "",
  version: `${key}-v1`,
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments: [],
  questions: [],
  outcomes: [],
  ...(parent === undefined ? {} : { parent: `hylla.work@main/card/${parent}` }),
});

const p = card("p", "ready");
const kids = Array.from({ length: 30 }, (_, i) =>
  card(`kid${i}`, i % 2 === 0 ? "ready" : "done", "p"),
);
const client = createHyllaClient({ transport: { kind: "tauri" } });

/** What the desktop answers a sub-card's move with. */
const move = { answer: (): unknown => undefined };

/**
 * The card as the page draws it: its handlers made anew on each draw, and the
 * columns and kinds as a board read hands them, which may be new but equal.
 */
const detail = (
  columns: KanbanColumn[] = COLUMNS,
  kinds: KanbanTag[] = KINDS,
) => (
  <KanbanCardDetail
    card={p}
    columns={columns}
    kinds={kinds}
    boardCards={[p, ...kids]}
    client={client}
    onAnswered={() => {}}
    onClose={() => {}}
    onDeleted={() => {}}
    onArchived={() => {}}
    onMoved={() => {}}
  />
);

it("opening a card with 30 sub-cards draws each row once", () => {
  render(detail());
  expect([...drawn.rows].sort()).toEqual(kids.map((k) => k.id).sort());
});

it("a draw of the card that changed no sub-card draws no row again", () => {
  const view = render(detail());
  drawn.rows = [];
  act(() => view.rerender(detail()));
  expect(drawn.rows).toEqual([]);
});

it("a board read with equal columns and kinds draws no row again", () => {
  const view = render(detail());
  drawn.rows = [];
  // A new list of the same columns, then new columns equal to them, as a
  // board read hands them out.
  act(() => view.rerender(detail([...COLUMNS], [...KINDS])));
  act(() =>
    view.rerender(
      detail(
        COLUMNS.map((c) => ({ ...c })),
        KINDS.map((k) => ({ ...k })),
      ),
    ),
  );
  expect(drawn.rows).toEqual([]);
});

it("a character typed in the reply box draws no row again", () => {
  render(detail());
  openPinnedBox();
  const box = within(screen.getByTestId("kanban-comment-form")).getByRole(
    "textbox",
  ) as HTMLTextAreaElement;
  drawn.rows = [];
  box.focus();
  fireEvent.change(box, { target: { value: "a" } });
  expect(box.value).toBe("a");
  expect(drawn.rows).toEqual([]);
});

/** Moves sub-card `kid` to `column` from its row's state chip. */
const moveFromRow = async (kid: KanbanFreeCard, column: string) => {
  fireEvent.click(
    document.querySelector(
      `[data-sub-card-row="${kid.id}"] [data-state-chip]`,
    ) as HTMLElement,
  );
  const picker = await screen.findByTestId("kanban-sub-card-move-to");
  drawn.rows = [];
  fireEvent.click(within(picker).getByRole("button", { name: column }));
};

const kid = kids[2];
const moved = (column: string) => () => ({
  card_id: kid.id,
  version: "kid2-v2",
  column,
  archived: false,
});
// Each case: how the desktop answers the move, and the alert left on the row.
const moves: [string, () => unknown, string | null][] = [
  ["a move", moved("done"), null],
  [
    "a move the desktop left undone",
    moved("ready"),
    "Card not moved. Its state has not changed.",
  ],
  [
    "a refused move",
    () => {
      throw "the card changed since";
    },
    "the card changed since",
  ],
];
for (const [what, answer, alert] of moves) {
  it(`${what} of one sub-card draws that row only`, async () => {
    move.answer = answer;
    render(detail());
    await moveFromRow(kid, "Done");
    const row = document.querySelector(
      `[data-sub-card-row="${kid.id}"]`,
    ) as HTMLElement;
    await waitFor(() =>
      expect(
        row.querySelector("[data-state-chip]")?.getAttribute("aria-disabled"),
      ).toBeNull(),
    );
    expect(within(row).queryByRole("alert")?.textContent ?? null).toBe(alert);
    expect(drawn.rows.length).toBeGreaterThan(0);
    expect(new Set(drawn.rows)).toEqual(new Set([kid.id]));
  });
}
