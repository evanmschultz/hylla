// @vitest-environment jsdom

import type { LinkCandidates, LinkRequest } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { LinkPicker } from "./LinkPicker";

// The picker and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  // cmdk keeps the chosen row in sight; jsdom draws nothing to scroll.
  Element.prototype.scrollIntoView = () => {};
  // cmdk sizes its list by one; jsdom lays nothing out, so none ever fires.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

function card(title: string) {
  return { kind: "card" as const, id: title, title, column: "backlog" };
}

/** A page of cards by these titles, with `more` still to come after them. */
function cards(titles: string[], more = 0): LinkCandidates {
  return {
    mode: "card",
    items: titles.map(card),
    start: 0,
    total: titles.length + more,
    ...(more > 0 ? { next: titles.length } : {}),
  };
}

/** Opens the picker, its desktop answering each query from `byQuery`. */
async function openPicker(
  byQuery: (query: string, cursor?: number) => LinkCandidates,
) {
  const d = desktop({
    hylla_link_candidates: ({ request }) => {
      const r = request as { query: string; cursor?: number };
      return byQuery(r.query, r.cursor);
    },
    hylla_kanban_card: () => ({ card: null, free_card: { archived: false } }),
  });
  const onPick = vi.fn();
  const links: LinkRequest[] = [];
  render(
    <LinkPicker
      client={d.client}
      linking={{ links, setLinks: () => {} }}
      phone={false}
      onPick={onPick}
      onClose={() => {}}
    />,
  );
  const input = (await screen.findByRole("combobox", {
    name: "Link to",
  })) as HTMLInputElement;
  return { input, onPick };
}

function row(title: string): HTMLElement {
  return screen.getByRole("option", { name: new RegExp(`^${title}`) });
}

function typeInQuery(input: HTMLInputElement, chars: string): void {
  for (const ch of chars) {
    fireEvent.change(input, { target: { value: input.value + ch } });
  }
}

/** The row the combobox names as chosen, and that row marked selected. */
async function chosenIs(input: HTMLInputElement, title: string) {
  await waitFor(() => {
    const at = document.getElementById(
      input.getAttribute("aria-activedescendant") ?? "",
    );
    expect(at).toBe(row(title));
    expect(row(title).getAttribute("aria-selected")).toBe("true");
  });
}

describe("the [[ picker's chosen row", () => {
  it("goes to the best match when typed words bring a new list, though the old choice is still on it", async () => {
    const { input, onPick } = await openPicker((q) =>
      q === ""
        ? cards(["Xray", "Yak", "Zeta"])
        : cards(["Yew", "Xray", "Zeta"]),
    );
    await chosenIs(input, "Xray");
    typeInQuery(input, "zeta");
    await screen.findByRole("option", { name: /^Yew/ });
    await chosenIs(input, "Yew");
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(onPick).toHaveBeenCalledWith("Yew", { kind: "card", id: "Yew" }),
    );
  });

  it("goes to the first row after more typing, though the arrow keys moved it", async () => {
    const { input } = await openPicker((q) =>
      q === ""
        ? cards(["Xray", "Yak", "Zeta"])
        : cards(["Zeta", "Yak", "Xray"]),
    );
    await chosenIs(input, "Xray");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    await chosenIs(input, "Yak");
    typeInQuery(input, "z");
    await waitFor(() =>
      expect(screen.getAllByRole("option")[0]).toBe(row("Zeta")),
    );
    await chosenIs(input, "Zeta");
  });

  it("keeps a choice the arrow keys moved when Show more adds rows", async () => {
    const { input } = await openPicker((_, cursor) =>
      cursor === undefined
        ? cards(["Xray", "Yak", "Zeta"], 2)
        : { ...cards(["Quill", "Rook"]), start: 3, total: 5 },
    );
    await chosenIs(input, "Xray");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    await chosenIs(input, "Yak");
    fireEvent.click(screen.getByRole("button", { name: "Show 2 more" }));
    await screen.findByRole("option", { name: /^Rook/ });
    await chosenIs(input, "Yak");
  });
});
