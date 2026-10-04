// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// Only the desktop's command is answered here, in its own reply shape.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    if (cmd !== "fs_search") throw new Error(`unexpected command ${cmd}`);
    return {
      hits: [
        {
          path: "/w/src/main.ts",
          rel: "src/main.ts",
          name: "main.ts",
          is_dir: false,
        },
      ],
      truncated: true,
      skipped_protected: ["/w/Library"],
    };
  },
}));

import { ExplorerSearch } from "./ExplorerSearch";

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

  it("asks for a second letter at body size", () => {
    show();
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "a" },
    });
    const hint = screen.getByText("Type 2 or more letters to search.");
    expect(remOf(hint)).toBeGreaterThanOrEqual(BODY_REM);
  });

  it("says what it skipped and that results are partial at body size", async () => {
    show();
    fireEvent.change(screen.getByPlaceholderText("Search files…"), {
      target: { value: "ma" },
    });
    const skipped = await waitFor(() =>
      screen.getByTestId("explorer-search-skipped-protected"),
    );
    const partial = screen.getByText(/Showing partial results/);
    expect({ skipped: remOf(skipped), partial: remOf(partial) }).toEqual({
      skipped: expect.any(Number),
      partial: expect.any(Number),
    });
    expect(remOf(skipped)).toBeGreaterThanOrEqual(BODY_REM);
    expect(remOf(partial)).toBeGreaterThanOrEqual(BODY_REM);
  });

  it("gives a hit's path at body size, muted as the rest of what it says", async () => {
    show();
    fireEvent.change(screen.getByRole("textbox", { name: "Search files" }), {
      target: { value: "ma" },
    });
    const path = await waitFor(() => screen.getByText("src/main.ts"));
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
    const path = await waitFor(() => screen.getByText("src/main.ts"));
    const name = screen.getByText("main.ts");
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
