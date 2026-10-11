// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { ExplorerSearch } from "./ExplorerSearch";

/**
 * The order hits are listed in. The desktop ranks every match before it
 * pages (`rank_fuzzy` in `search.rs`): by score, then the shorter path, then
 * the name in natural order. Best match shows that order as sent; A–Z sorts
 * by name.
 */

type Hit = {
  path: string;
  rel: string;
  name: string;
  is_dir: boolean;
  score: number;
};

const hit = (rel: string, score: number): Hit => ({
  path: `/w/${rel}`,
  rel,
  name: rel.slice(rel.lastIndexOf("/") + 1),
  is_dir: false,
  score,
});

/**
 * One page as the desktop sends it. Where scores tie, `file10.txt` comes
 * before `a/file2.txt` because its path is shorter: no sort on the phone's
 * side would put it there.
 */
const RANKED: Hit[] = [
  hit("zf.txt", 90),
  hit("file9.txt", 50),
  hit("file10.txt", 50),
  hit("file11.txt", 50),
  hit("a/file2.txt", 50),
  hit("b/afile.txt", 30),
];

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => {
  cleanup();
  clearMocks();
});

async function search(): Promise<void> {
  mockIPC((cmd) => {
    if (cmd !== "fs_search") throw new Error(`unexpected command ${cmd}`);
    return {
      hits: RANKED,
      total: RANKED.length,
      truncated: false,
      scan_limit: 50_000,
      skipped_protected: [],
    };
  });
  render(
    <ExplorerSearch
      rootPath="/w"
      onOpenFile={() => {}}
      open
      onRequestClose={() => {}}
      touch
    />,
  );
  fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
    target: { value: "f" },
  });
  await waitFor(() => expect(listed()).toHaveLength(RANKED.length));
}

const listed = () =>
  [...document.querySelectorAll("[data-search-hit]")].map(
    (el) => el.getAttribute("data-search-hit") ?? "",
  );

async function pick(name: string): Promise<void> {
  const button = screen.getByTestId("explorer-search-filter");
  fireEvent.keyDown(button, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitemradio", { name }));
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
}

describe("the order of a search's hits", () => {
  it("is the desktop's ranking, as sent, under Best match", async () => {
    await search();
    expect(listed()).toEqual(RANKED.map((h) => h.rel));
  });

  it("is by name, numbers by value, under A–Z", async () => {
    await search();
    await pick("A–Z");
    await waitFor(() =>
      expect(listed()).toEqual([
        "b/afile.txt",
        "a/file2.txt",
        "file9.txt",
        "file10.txt",
        "file11.txt",
        "zf.txt",
      ]),
    );
    await pick("Best match");
    await waitFor(() => expect(listed()).toEqual(RANKED.map((h) => h.rel)));
  });
});
