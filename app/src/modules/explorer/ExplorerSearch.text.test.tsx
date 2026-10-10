// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { ExplorerSearch } from "./ExplorerSearch";

// Only the desktop's command is answered here, at the Tauri boundary, in its
// own reply shape: one page of a long list, a walk that stopped at its bound,
// and a guarded folder left out.
beforeEach(() => {
  mockIPC((cmd) => {
    if (cmd !== "fs_search") throw new Error(`unexpected command ${cmd}`);
    return {
      hits: [
        {
          path: "/w/src/main.ts",
          rel: "src/main.ts",
          name: "main.ts",
          is_dir: false,
          score: 140,
        },
      ],
      total: 450,
      truncated: true,
      scan_limit: 50_000,
      skipped_protected: ["/w/Library"],
    };
  });
});
afterEach(clearMocks);

beforeAll(() => {
  // Radix's scroll area measures itself with this.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  // jsdom lays nothing out and leaves this out; the list scrolls its pick in.
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(cleanup);

/**
 * The explorer's body text: a tree row's name. A line the search says to the
 * reader is read as body text, so it is never smaller than a row.
 */
const BODY_REM = 0.8125;

/** The rem size a Tailwind text class asks for, or null where none is given. */
function remOf(el: Element): number | null {
  for (const c of (el.getAttribute("class") ?? "").split(/\s+/)) {
    if (c === "text-xs") return 0.75;
    if (c === "text-sm") return 0.875;
    if (c === "text-base") return 1;
    const m = /^text-\[([\d.]+)rem\]$/.exec(c);
    if (m) return Number(m[1]);
  }
  return null;
}

function show(): void {
  render(
    <ExplorerSearch
      rootPath="/w"
      onOpenFile={() => {}}
      open
      onRequestClose={() => {}}
    />,
  );
}

describe("what the file search says reads as body text", () => {
  it("the instrument reads each size it may meet", () => {
    const at = (cls: string) => {
      const el = document.createElement("div");
      el.className = cls;
      return remOf(el);
    };
    expect(at("px-3 text-[0.6875rem]")).toBe(0.6875);
    expect(at("text-xs")).toBe(0.75);
    expect(at("text-sm py-1")).toBe(0.875);
    expect(at("px-3")).toBeNull();
  });

  it("searches from the first letter and says nothing about a second", async () => {
    show();
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "m" },
    });
    await waitFor(() => screen.getByText("main.ts"));
    expect(screen.queryByText(/or more letters/)).toBeNull();
  });

  it("says what it skipped, how many there are and where the walk stopped, short, at body size", async () => {
    show();
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "ma" },
    });
    const skipped = await waitFor(() =>
      screen.getByTestId("explorer-search-skipped-protected"),
    );
    expect(skipped.textContent).toBe("1 protected folder skipped");
    const count = screen.getByText("1 of 450");
    const stopped = screen.getByTestId("explorer-search-stopped");
    expect(stopped.textContent).toBe(
      `Stopped after ${(50_000).toLocaleString()} items. Search a smaller folder.`,
    );
    // Nothing reads as if the list were whole, or as a cap with no number.
    expect(screen.queryByText(/Some results only|Type more/)).toBeNull();
    for (const said of [skipped, count, stopped]) {
      expect(remOf(said)).toBeGreaterThanOrEqual(BODY_REM);
    }
  });

  it("names each skipped folder on a tap, and folds them away on another", async () => {
    show();
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "ma" },
    });
    const skipped = await waitFor(() =>
      screen.getByTestId("explorer-search-skipped-protected"),
    );
    const press = within(skipped).getByRole("button", {
      name: "Show 1 protected folder skipped",
    });
    const list = document.getElementById(
      press.getAttribute("aria-controls") ?? "",
    );
    expect(press.getAttribute("aria-expanded")).toBe("false");
    expect(list?.hidden).toBe(true);
    // The line's words open it, not only its arrow (DL-564).
    fireEvent.click(within(skipped).getByText("1 protected folder skipped"));
    expect(press.getAttribute("aria-expanded")).toBe("true");
    expect(list?.hidden).toBe(false);
    // The whole path, on one line, so its end can be the part kept; the
    // marks that hold its direction are not read as characters.
    expect(list?.textContent?.replace(/‎/g, "")).toBe("/w/Library");
    fireEvent.click(skipped);
    expect(list?.hidden).toBe(true);
  });

  it("gives a hit's path at body size, muted as the rest of what it says", async () => {
    show();
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "ma" },
    });
    const path = await waitFor(() => screen.getByText("src"));
    expect({
      rem: remOf(path),
      muted: (path.getAttribute("class") ?? "")
        .split(/\s+/)
        .includes("text-muted-foreground"),
    }).toEqual({ rem: BODY_REM, muted: true });
  });
});

/** The size a span is drawn at: its own class, else the nearest one above. */
function drawnRem(el: Element | null): number | null {
  for (let at = el; at !== null; at = at.parentElement) {
    const rem = remOf(at);
    if (rem !== null) return rem;
  }
  return null;
}

describe("a search hit", () => {
  it("names the file at least as large as its path, and first", async () => {
    show();
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "ma" },
    });
    const path = await waitFor(() => screen.getByText("src"));
    const name = screen.getByText("main.ts");
    // Where it is, never its name a second time.
    expect(screen.queryByText("src/main.ts")).toBeNull();
    const pathRem = drawnRem(path) ?? 0;
    expect({
      nameAtLeastPath: (drawnRem(name) ?? 0) >= pathRem,
      nameFirst: Boolean(
        name.compareDocumentPosition(path) & Node.DOCUMENT_POSITION_FOLLOWING,
      ),
    }).toEqual({ nameAtLeastPath: true, nameFirst: true });
  });
});

describe("the file search field", () => {
  it("has a name of its own, not only a placeholder", () => {
    show();
    const field = screen.getByPlaceholderText("Search files…");
    expect(screen.getByRole("textbox", { name: "Search files" })).toBe(field);
  });
});
