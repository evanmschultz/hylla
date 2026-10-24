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
import { CardHeader } from "./CardHeader";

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
