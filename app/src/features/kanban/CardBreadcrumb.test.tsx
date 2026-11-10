// @vitest-environment jsdom
import type { KanbanFreeCard } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { CardBreadcrumb } from "./CardBreadcrumb";

const scrollDescriptor = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  "scrollIntoView",
);
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  if (scrollDescriptor)
    Object.defineProperty(
      HTMLElement.prototype,
      "scrollIntoView",
      scrollDescriptor,
    );
  else
    delete (HTMLElement.prototype as { scrollIntoView?: unknown })
      .scrollIntoView;
});
const card = (id: string, parent?: string) =>
  ({ id, title: `Card ${id}`, parent }) as KanbanFreeCard;
it("names every ancestor in order and opens the chosen parent", () => {
  const cards = [card("root"), card("parent", "root"), card("child", "parent")];
  const onOpen = vi.fn();
  render(<CardBreadcrumb card={cards[2]} cards={cards} onOpen={onOpen} />);
  expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual([
    "Card root",
    "Card parent",
  ]);
  fireEvent.click(screen.getByRole("button", { name: "Card root" }));
  expect(onOpen).toHaveBeenCalledWith("root");
  expect(screen.getByText("Card child").getAttribute("aria-current")).toBe(
    "page",
  );
});
it("keeps the current level visible after navigating to another card", () => {
  const scroll = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
    configurable: true,
    value: scroll,
  });
  const cards = [card("root"), card("parent", "root"), card("child", "parent")];
  const view = render(
    <CardBreadcrumb card={cards[1]} cards={cards} onOpen={vi.fn()} />,
  );
  expect(scroll).toHaveBeenLastCalledWith({ block: "nearest", inline: "end" });
  scroll.mockClear();
  view.rerender(
    <CardBreadcrumb card={cards[2]} cards={cards} onOpen={vi.fn()} />,
  );
  expect(scroll).toHaveBeenCalledOnce();
  delete (HTMLElement.prototype as { scrollIntoView?: unknown }).scrollIntoView;
});
it("omits an empty breadcrumb and stops at a missing ancestor", () => {
  const root = card("root");
  const view = render(
    <CardBreadcrumb card={root} cards={[root]} onOpen={vi.fn()} />,
  );
  expect(screen.queryByRole("navigation")).toBeNull();
  view.rerender(
    <CardBreadcrumb
      card={card("child", "missing")}
      cards={[]}
      onOpen={vi.fn()}
    />,
  );
  expect(screen.queryByRole("navigation")).toBeNull();
});
it("ends an ancestor loop that does not include the current card", () => {
  const cards = [card("child", "a"), card("a", "b"), card("b", "a")];
  render(<CardBreadcrumb card={cards[0]} cards={cards} onOpen={vi.fn()} />);
  expect(
    screen.getAllByRole("button").map((button) => button.textContent),
  ).toEqual(["Card b", "Card a"]);
});
it("ends a stored loop without repeating the current card", () => {
  const a = card("a", "b"),
    b = card("b", "a");
  render(<CardBreadcrumb card={a} cards={[a, b]} onOpen={vi.fn()} />);
  expect(screen.getAllByRole("button")).toHaveLength(1);
});
