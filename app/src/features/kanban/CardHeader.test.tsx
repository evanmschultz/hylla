// @vitest-environment jsdom

import type { KanbanFreeCard } from "@/lib/hylla";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CardHeader, colourStyle } from "./CardHeader";

afterEach(() => {
  cleanup();
  document.documentElement.style.removeProperty("--board-colour-blue");
  document.documentElement.style.removeProperty("--board-colour-custom");
});
const card = {
  id: "c",
  title: "A card",
  column: "ready",
  kind: "note",
} as KanbanFreeCard;
const columns = [
  { name: "ready", label: "Ready", position: 0, colour: "blue" },
  { name: "done", label: "Done", position: 1, colour: "green" },
];
it("names the state in plain words where it cannot be changed", () => {
  render(<CardHeader card={card} columns={columns} title="A card" />);
  expect(screen.queryByRole("combobox")).toBeNull();
  expect(screen.queryByRole("button")).toBeNull();
  expect(document.querySelector("[data-card-state]")?.textContent).toBe(
    "Ready",
  );
});
it("makes the state chip a touch-sized button that hands over its press, and draws no select", () => {
  const onChangeState = vi.fn();
  const view = render(
    <CardHeader
      card={card}
      columns={columns}
      title="A card"
      onChangeState={onChangeState}
    />,
  );
  const chip = screen.getByRole("button", {
    name: "State of A card: Ready. Change",
  });
  expect(chip.getAttribute("aria-haspopup")).toBe("dialog");
  expect(chip.className).toContain("min-h-(--touch-target)");
  expect(chip.className).toContain("focus-visible:outline-ring");
  expect(view.container.querySelector("svg")).toBeTruthy();
  expect(view.container.querySelectorAll("select, option")).toHaveLength(0);
  expect(document.querySelector("[data-card-state]")?.textContent).toBe(
    "Ready",
  );
  fireEvent.click(chip);
  expect(onChangeState).toHaveBeenCalledWith(chip);
  view.rerender(
    <CardHeader
      card={card}
      columns={columns}
      title="A card"
      onChangeState={onChangeState}
      busy
    />,
  );
  // Still focusable while it moves, so focus stays on it; a press does nothing.
  expect(chip.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(chip);
  expect(onChangeState).toHaveBeenCalledTimes(1);
});
it("reports a missing theme colour and clears the warning when the theme supplies it", async () => {
  render(<CardHeader card={card} columns={columns} title="A card" />);
  expect(screen.getByText("Theme has no board colour “blue”.")).toBeTruthy();
  document.documentElement.style.setProperty("--board-colour-blue", "#123456");
  await waitFor(() =>
    expect(screen.queryByText("Theme has no board colour “blue”.")).toBeNull(),
  );
});
it("reports missing kind colours and updates when their token appears", async () => {
  const view = render(
    <CardHeader
      card={card}
      columns={columns}
      kinds={[{ name: "note", label: "Note", colour: "custom" }]}
      title="A card"
    />,
  );
  expect(
    screen.getByText("Theme has no board colour “custom” for this kind."),
  ).toBeTruthy();
  document.documentElement.style.setProperty(
    "--board-colour-custom",
    "#abcdef",
  );
  await waitFor(() =>
    expect(
      screen.queryByText("Theme has no board colour “custom” for this kind."),
    ).toBeNull(),
  );
  view.unmount();
  document.documentElement.style.removeProperty("--board-colour-custom");
  render(
    <CardHeader
      card={card}
      columns={[{ name: "ready", position: 0 }]}
      kinds={[{ name: "note", label: null, colour: null }]}
      title="A card"
    />,
  );
  expect(screen.getByText("No state colour declared.")).toBeTruthy();
  expect(screen.getByText("No kind colour declared.")).toBeTruthy();
});
it("resolves non-first declarations and refreshes warnings when the card changes", () => {
  const kinds = [
    { name: "other", label: "Other", colour: "red" },
    { name: "note", label: "Note", colour: "grey" },
  ];
  const view = render(
    <CardHeader
      card={{ ...card, column: "done" }}
      columns={columns}
      kinds={kinds}
      title="A card"
    />,
  );
  expect(screen.getByText("Done")).toBeTruthy();
  expect(screen.getByText("Note")).toBeTruthy();
  expect(screen.queryByText("Other")).toBeNull();
  expect(screen.getByText("Theme has no board colour “green”.")).toBeTruthy();
  view.rerender(
    <CardHeader
      card={{ ...card, column: "missing", kind: "unknown" }}
      columns={columns}
      kinds={kinds}
      title="A card"
    />,
  );
  expect(screen.getByText("Missing")).toBeTruthy();
  expect(screen.getByText("No state colour declared.")).toBeTruthy();
  expect(screen.queryByText("Note")).toBeNull();
});
it("paints a declared colour by its token and an undeclared one muted", () => {
  expect(colourStyle("blue")).toEqual({
    borderLeftColor: "var(--board-colour-blue, var(--muted-foreground))",
  });
  expect(colourStyle(null)).toEqual({
    borderLeftColor: "var(--muted-foreground)",
  });
  expect(colourStyle(undefined)).toEqual({
    borderLeftColor: "var(--muted-foreground)",
  });
});
it("shows no kind for a card without one, and a kind's name where it has no label", () => {
  const plain = { ...card, kind: undefined } as KanbanFreeCard;
  const view = render(
    <CardHeader card={plain} columns={columns} title="A card" />,
  );
  // Only the warning about the state's colour stands under the line.
  const under = [
    ...view.container.querySelectorAll("[data-card-header] > span"),
  ].filter((s) => !s.hasAttribute("data-board-colour-warning"));
  expect(under).toEqual([]);
  view.unmount();
  render(
    <CardHeader
      card={card}
      columns={columns}
      kinds={[{ name: "note", label: null, colour: "grey" }]}
      title="A card"
    />,
  );
  const badge = screen.getByText("note");
  expect(badge.getAttribute("title")).toBe("note");
});
it("puts kind and attention on the title's line only when compact", () => {
  const props = {
    card,
    columns,
    kinds: [{ name: "note", label: "Note", colour: "grey" }],
    title: "A card",
    attention: <span data-testid="mark">1 open</span>,
  };
  const line = (root: HTMLElement) =>
    root.querySelector("[data-card-header] > div") as HTMLElement;
  const open = render(<CardHeader {...props} />);
  expect(line(open.container).contains(screen.getByText("Note"))).toBe(false);
  expect(line(open.container).contains(screen.getByTestId("mark"))).toBe(false);
  open.unmount();
  const folded = render(<CardHeader {...props} compact />);
  expect(line(folded.container).contains(screen.getByText("Note"))).toBe(true);
  expect(line(folded.container).contains(screen.getByTestId("mark"))).toBe(
    true,
  );
});
it("draws the state dot in the column's colour, muted without one", () => {
  const dot = (root: HTMLElement) =>
    root.querySelector("[data-card-header] span[aria-hidden]") as HTMLElement;
  const view = render(
    <CardHeader card={card} columns={columns} title="A card" />,
  );
  expect(dot(view.container).style.backgroundColor).toBe(
    "var(--board-colour-blue, var(--muted-foreground))",
  );
  view.unmount();
  const bare = render(
    <CardHeader
      card={card}
      columns={[{ name: "ready", label: "Ready", position: 0 }]}
      title="A card"
    />,
  );
  expect(dot(bare.container).style.backgroundColor).toBe(
    "var(--muted-foreground)",
  );
});
it("counts a blank token as missing", () => {
  document.documentElement.style.setProperty("--board-colour-blue", "  ");
  render(<CardHeader card={card} columns={columns} title="A card" />);
  expect(screen.getByText("Theme has no board colour “blue”.")).toBeTruthy();
});
it("rechecks the theme when the card's column changes, and stops watching once gone", () => {
  document.documentElement.style.setProperty("--board-colour-blue", "#123456");
  const disconnect = vi.spyOn(MutationObserver.prototype, "disconnect");
  const view = render(
    <CardHeader card={card} columns={columns} title="A card" />,
  );
  expect(screen.queryByText(/Theme has no board colour/)).toBeNull();
  view.rerender(
    <CardHeader
      card={{ ...card, column: "done" }}
      columns={columns}
      title="A card"
    />,
  );
  expect(screen.getByText("Theme has no board colour “green”.")).toBeTruthy();
  const before = disconnect.mock.calls.length;
  view.unmount();
  expect(disconnect.mock.calls.length).toBeGreaterThan(before);
  disconnect.mockRestore();
});
it("names state and kind with their declared theme token", () => {
  render(
    <CardHeader
      card={card}
      columns={columns}
      kinds={[{ name: "note", label: "Note", colour: "grey" }]}
      title="A card"
    />,
  );
  expect(screen.getByText("Ready")).toBeTruthy();
  expect(screen.getByText("Note").style.borderLeftColor).toBe(
    "var(--board-colour-grey, var(--muted-foreground))",
  );
});
