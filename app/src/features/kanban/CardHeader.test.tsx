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
it("keeps the actual state after a refused move and says the failure", async () => {
  const onMove = vi.fn().mockResolvedValue(false);
  render(
    <CardHeader card={card} columns={columns} title="A card" onMove={onMove} />,
  );
  const select = screen.getByRole("combobox", { name: "State of A card" });
  fireEvent.change(select, { target: { value: "done" } });
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain("not moved"),
  );
  expect(onMove).toHaveBeenCalledWith("done");
  expect((select as HTMLSelectElement).value).toBe("ready");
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
it("keeps the state and unlocks the picker after a thrown move error", async () => {
  const onMove = vi.fn().mockRejectedValue(new Error("Move refused"));
  render(
    <CardHeader card={card} columns={columns} title="A card" onMove={onMove} />,
  );
  const select = screen.getByRole("combobox") as HTMLSelectElement;
  expect(screen.queryByRole("alert")).toBeNull();
  expect(select.disabled).toBe(false);
  fireEvent.change(select, { target: { value: "done" } });
  expect(select.disabled).toBe(true);
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toBe("Move refused"),
  );
  expect(select.disabled).toBe(false);
  expect(select.value).toBe("ready");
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
it("draws no title box where the title lives elsewhere", () => {
  const view = render(<CardHeader card={card} columns={columns} />);
  const line = view.container.querySelector(
    "[data-card-header] > div",
  ) as HTMLElement;
  // The state chip is the line's first child: nothing waits for a title.
  expect(line.firstElementChild?.textContent).toBe("Ready");
});
it("clears an earlier move failure when the next move starts", async () => {
  const onMove = vi
    .fn()
    .mockResolvedValueOnce(false)
    .mockImplementationOnce(() => new Promise<boolean>(() => {}));
  render(
    <CardHeader card={card} columns={columns} title="A card" onMove={onMove} />,
  );
  const select = screen.getByRole("combobox");
  fireEvent.change(select, { target: { value: "done" } });
  await waitFor(() => expect(screen.getByRole("alert")).toBeTruthy());
  fireEvent.change(select, { target: { value: "done" } });
  await waitFor(() => expect(onMove).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole("alert")).toBeNull();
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
