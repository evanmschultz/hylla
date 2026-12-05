// @vitest-environment jsdom
/**
 * A keystroke in the reply box draws the whole card; a thread item drawn
 * again on each of those draws makes typing on a long thread slow. Each item
 * is counted by its body, its costly part. The bound is a count, never a time.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import {
  createHyllaClient,
  type KanbanColumn,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DraftBoard } from "./boardDraft.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// Counts each entry body drawn. The real body still draws.
const drawn = vi.hoisted(() => ({ bodies: [] as string[] }));
vi.mock("./EntryBody", async (original) => {
  const real = await original<typeof import("./EntryBody")>();
  return {
    ...real,
    EntryBody: (props: Parameters<typeof real.EntryBody>[0]) => {
      drawn.bodies.push(props.entry.id);
      return real.EntryBody(props);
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
  drawn.bodies = [];
  mockWindows("main");
  const drafts = new DraftBoard().answers();
  mockIPC(
    (cmd, args) => {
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
];

const comments = Array.from({ length: 20 }, (_, i) => ({
  id: `c${i}`,
  kind: "comment" as const,
  author: i % 2 === 0 ? "builder" : "orchestrator",
  body: `Comment ${i}.`,
  to: ["orchestrator"],
  sent_at: `2026-11-01T10:${String(i).padStart(2, "0")}:00Z`,
}));
const p: KanbanFreeCard = {
  id: "hylla.work@main/card/p",
  title: "Card p",
  column: "ready",
  branch: null,
  body: "",
  version: "p-v1",
  author: "orchestrator",
  created_seq: 1,
  topped_seq: 1,
  updated_seq: 1,
  comments,
  questions: [],
  outcomes: [],
};
const client = createHyllaClient({ transport: { kind: "tauri" } });

it("a character typed in the reply box draws no thread item again", () => {
  render(
    <KanbanCardDetail
      card={p}
      columns={COLUMNS}
      kinds={[]}
      boardCards={[p]}
      client={client}
      onAnswered={() => {}}
      onClose={() => {}}
      onDeleted={() => {}}
      onArchived={() => {}}
      onMoved={() => {}}
    />,
  );
  expect(new Set(drawn.bodies)).toEqual(new Set(comments.map((c) => c.id)));
  openPinnedBox();
  const box = within(screen.getByTestId("kanban-comment-form")).getByRole(
    "textbox",
  ) as HTMLTextAreaElement;
  drawn.bodies = [];
  box.focus();
  fireEvent.change(box, { target: { value: "a" } });
  expect(box.value).toBe("a");
  expect(drawn.bodies).toEqual([]);
});
