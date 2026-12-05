// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  clearFieldDraft,
  fieldDraftKey,
  installDeviceDrafts,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import {
  installUnopenedDrafts,
  MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SubCardRow } from "./SubCardRow";

beforeEach(() => {
  stubDraftStorage();
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
const card = {
  id: "row",
  title: "A nested card",
  column: "ready",
  author: "builder",
  questions: [],
} as unknown as KanbanFreeCard;
const columns = [
  { name: "ready", label: "Ready", position: 0, colour: "blue" },
];
it("starts collapsed and remembers expansion on this device after remount", () => {
  const props = { card, columns, title: card.title, onOpen: vi.fn() };
  const first = render(
    <SubCardRow {...props}>
      <p>Expanded marks</p>
    </SubCardRow>,
  );
  expect(screen.queryByText("Expanded marks")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Expand A nested card" }));
  expect(screen.getByText("Expanded marks")).toBeTruthy();
  expect(
    localStorage.getItem(
      `hylla:sub-card-expanded:${encodeURIComponent(card.id)}`,
    ),
  ).toBe("true");
  expect(
    screen
      .getByRole("button", { name: "Collapse A nested card" })
      .getAttribute("aria-expanded"),
  ).toBe("true");
  first.unmount();
  render(
    <SubCardRow {...props}>
      <p>Expanded marks</p>
    </SubCardRow>,
  );
  expect(screen.getByText("Expanded marks")).toBeTruthy();
});
it("wears the unread bubble and a bold title while collapsed on a card with news", () => {
  const view = render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
      unseen
    />,
  );
  const row = view.container.querySelector(
    "[data-sub-card-row]",
  ) as HTMLElement;
  expect(row.querySelector("[data-unseen]")).not.toBeNull();
  const open = screen.getByRole("button", { name: "Open A nested card" });
  expect(open.getAttribute("data-attention")).toBe("");
  expect(open.className).toContain("font-bold");
  fireEvent.click(screen.getByRole("button", { name: "Expand A nested card" }));
  // The caller's expanded body owns the cue from here; the row hands it over.
  expect(row.querySelectorAll("[data-unseen]")).toHaveLength(0);
  expect(open.getAttribute("data-attention")).toBeNull();
  expect(open.className).not.toContain("font-bold");
  view.unmount();
  // Nothing seen: no bubble, no bold.
  const quiet = render(
    <SubCardRow
      card={{ ...card, id: "quiet" } as KanbanFreeCard}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(quiet.container.querySelector("[data-unseen]")).toBeNull();
  expect(
    screen.getByRole("button", { name: "Open A nested card" }).className,
  ).not.toContain("font-bold");
});
it("keeps open questions and answer drafts visible while collapsed", () => {
  const asking = {
    ...card,
    questions: [{ id: "q", answers: [] }],
  } as unknown as KanbanFreeCard;
  writeFieldDraft(
    fieldDraftKey("board-answer", card.id, "q"),
    "Keep this answer",
  );
  render(
    <SubCardRow
      card={asking}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.getByText("1 open question · Unsent draft")).toBeTruthy();
  expect(
    screen
      .getByRole("button", { name: "Expand A nested card" })
      .getAttribute("aria-expanded"),
  ).toBe("false");
});
it("retains comment-only drafts and reports unavailable draft storage", async () => {
  writeFieldDraft(fieldDraftKey("board-comment", card.id), "Keep this comment");
  const view = render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.getByText("Unsent draft")).toBeTruthy();
  // The tooltip names only what is there: no "0 open questions" beside a draft.
  const mark = view.container.querySelector("[data-sub-card-attention]");
  expect(mark?.getAttribute("title")).toBe("Unsent draft");
  view.unmount();
  await installUnopenedDrafts("unavailable");
  render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.getByText("Draft status unavailable")).toBeTruthy();
  expect(
    screen
      .getByRole("button", { name: "Expand A nested card" })
      .getAttribute("aria-expanded"),
  ).toBe("false");
});
it("reports a failed collapse save without hiding the open control", () => {
  vi.stubGlobal("localStorage", {
    getItem: () => null,
    length: 0,
    setItem: () => {
      throw new Error("full");
    },
  });
  render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Expand A nested card" }));
  expect(screen.getByRole("alert").textContent).toContain("cannot remember");
  expect(
    screen.getByRole("button", { name: "Open A nested card" }),
  ).toBeTruthy();
});
it("counts only unanswered questions and ignores blank drafts", () => {
  writeFieldDraft(fieldDraftKey("board-comment", card.id), "  ");
  writeFieldDraft(fieldDraftKey("board-answer", card.id, "blank"), "  ");
  const asking = {
    ...card,
    questions: [
      { id: "a", answers: [] },
      { id: "b", answers: [] },
      { id: "answered", answers: [{}] },
    ],
  } as unknown as KanbanFreeCard;
  const view = render(
    <SubCardRow
      card={asking}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.getByText("2 open questions")).toBeTruthy();
  expect(screen.queryByText(/Unsent draft/)).toBeNull();
  view.unmount();
  writeFieldDraft(
    fieldDraftKey("board-answer", card.id, "real"),
    "A real answer",
  );
  render(
    <SubCardRow
      card={asking}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.getByText("2 open questions · Unsent draft")).toBeTruthy();
});
it("shows a short mark on the folded row and the full words once expanded", () => {
  writeFieldDraft(fieldDraftKey("board-comment", card.id), "Keep this comment");
  const asking = {
    ...card,
    questions: [{ id: "q", answers: [] }],
  } as unknown as KanbanFreeCard;
  const view = render(
    <SubCardRow
      card={asking}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  const mark = () =>
    view.container.querySelector("[data-sub-card-attention]") as HTMLElement;
  expect(mark().querySelector("[aria-hidden]")?.textContent).toBe(
    "1 open · Draft",
  );
  expect(mark().querySelector(".sr-only")?.textContent).toBe(
    "1 open question · Unsent draft",
  );
  fireEvent.click(screen.getByRole("button", { name: "Expand A nested card" }));
  expect(mark().textContent).toBe("1 open question · Unsent draft");
  expect(mark().querySelector(".sr-only")).toBeNull();
});
it("marks unavailable draft storage briefly, and nothing for a quiet card", async () => {
  const quiet = render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(quiet.container.querySelector("[data-sub-card-attention]")).toBeNull();
  quiet.unmount();
  await installUnopenedDrafts("unavailable");
  const view = render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(
    view.container.querySelector("[data-sub-card-attention] [aria-hidden]")
      ?.textContent,
  ).toBe("Draft ?");
});
it("follows draft changes while the row stays mounted", () => {
  const cases = [
    {
      name: "an answer draft",
      key: fieldDraftKey("board-answer", card.id, "q"),
    },
    { name: "a comment draft", key: fieldDraftKey("board-comment", card.id) },
  ];
  for (const { name, key } of cases) {
    const view = render(
      <SubCardRow
        card={card}
        columns={columns}
        title={card.title}
        onOpen={vi.fn()}
      />,
    );
    const mark = () =>
      view.container.querySelector("[data-sub-card-attention] [aria-hidden]")
        ?.textContent ?? null;
    expect(mark(), `${name}: quiet before`).toBeNull();
    act(() => writeFieldDraft(key, "typed"));
    expect(mark(), `${name}: written`).toBe("Draft");
    act(() => clearFieldDraft(key));
    expect(mark(), `${name}: cleared`).toBeNull();
    view.unmount();
  }
});
it("drops the unavailable mark once the store opens under a mounted row", async () => {
  const drafts = new DeviceDrafts(new MemoryRecoveryStore());
  installDeviceDrafts(drafts);
  const view = render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  const mark = () =>
    view.container.querySelector("[data-sub-card-attention] [aria-hidden]")
      ?.textContent ?? null;
  expect(mark()).toBe("Draft ?");
  await act(() => drafts.load());
  expect(mark()).toBeNull();
});
it("draws its left bar in its own column's colour, folded until expanded", () => {
  const view = render(
    <SubCardRow
      card={{ ...card, column: "done", kind: "note" } as KanbanFreeCard}
      columns={[
        ...columns,
        { name: "done", label: "Done", position: 1, colour: "green" },
      ]}
      kinds={[{ name: "note", label: "Note", colour: "grey" }]}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  const row = view.container.querySelector(
    "[data-sub-card-row]",
  ) as HTMLElement;
  expect(row.style.borderLeftColor).toBe(
    "var(--board-colour-green, var(--muted-foreground))",
  );
  const line = () =>
    row.querySelector("[data-card-header] > div") as HTMLElement;
  // Folded, the header is compact: the kind sits on the title's line.
  expect(line().querySelector("[data-card-kind-colour]")).not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Expand A nested card" }));
  expect(line().querySelector("[data-card-kind-colour]")).toBeNull();
  expect(
    row.querySelector("[data-card-header] > [data-card-kind-colour]"),
  ).not.toBeNull();
});
it("draws a muted bar for a card in a column the board does not declare", () => {
  const view = render(
    <SubCardRow
      card={{ ...card, column: "gone" } as KanbanFreeCard}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(
    (view.container.querySelector("[data-sub-card-row]") as HTMLElement).style
      .borderLeftColor,
  ).toBe("var(--muted-foreground)");
});
it("exposes the full truncated title as a tooltip", () => {
  render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={vi.fn()}
    />,
  );
  expect(
    screen
      .getByRole("button", { name: "Open A nested card" })
      .getAttribute("title"),
  ).toBe(card.title);
});

it("opens the card independently of the expand button", () => {
  const onOpen = vi.fn();
  render(
    <SubCardRow
      card={card}
      columns={columns}
      title={card.title}
      onOpen={onOpen}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Expand A nested card" }));
  expect(onOpen).not.toHaveBeenCalled();
  const open = screen.getByRole("button", { name: "Open A nested card" });
  fireEvent.click(open);
  expect(onOpen).toHaveBeenCalledWith(open);
});
