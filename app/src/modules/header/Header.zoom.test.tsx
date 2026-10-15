// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SpaceSwitcherSlot } from "./Header";
import type { SearchInlineHandle } from "./SearchInline";

// `Header` pulls in the terminal module, which registers a Tauri event listener
// at IMPORT time. Hoisted so the shell exists before that import runs.
vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    transformCallback: (cb: unknown) => cb,
    invoke: async () => null,
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { windowLabel: "main", label: "main" },
    },
  };
  (globalThis as Record<string, unknown>).__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };
  // The OS plugin's own boundary: Hylla's `platform.ts` reads it for real and
  // finds a Mac.
  (globalThis as Record<string, unknown>).__TAURI_OS_PLUGIN_INTERNALS__ = {
    platform: "macos",
  };
  // Reports the width the test sets, so the header's narrow layouts can be
  // reached; jsdom lays nothing out.
  (globalThis as Record<string, unknown>).__headerWidth = 1200;
  (globalThis as Record<string, unknown>).ResizeObserver = class {
    cb: (e: unknown[]) => void;
    constructor(cb: (e: unknown[]) => void) {
      this.cb = cb;
    }
    observe(el: HTMLElement) {
      if (!el.hasAttribute("data-room")) return;
      const width = (globalThis as Record<string, unknown>)
        .__headerWidth as number;
      this.cb([{ contentRect: { width } }]);
    }
    unobserve() {}
    disconnect() {}
  };
});
const setHeaderWidth = (w: number) => {
  (globalThis as Record<string, unknown>).__headerWidth = w;
};
const { Header, NEW_TAB_WIDTH, SPACE_NAME_WIDTH } = await import("./Header");
const { NotificationBell } = await import(
  "@/modules/agents/components/NotificationBell"
);

afterEach(cleanup);

const slots: SpaceSwitcherSlot[] = [];
const props = () => ({
  tabs: [],
  activeId: 1,
  onSelect: vi.fn(),
  onNew: vi.fn(),
  onNewBlock: vi.fn(),
  onNewPrivate: vi.fn(),
  onNewPreview: vi.fn(),
  onNewEditor: vi.fn(),
  onNewGitGraph: vi.fn(),
  onClose: vi.fn(),
  onPin: vi.fn(),
  onRename: vi.fn(),
  onReorder: vi.fn(),
  onToggleSidebar: vi.fn(),
  onOpenCommandPalette: vi.fn(),
  onOpenGraph: vi.fn(),
  onOpenSettings: vi.fn(),
  onOpenSpaces: vi.fn(),
  spaceSwitcher: (slot: SpaceSwitcherSlot) => {
    slots.push(slot);
    return slot.triggerHidden ? null : (
      <button type="button" title="Spaces">
        Default
      </button>
    );
  },
  searchTarget: null as never,
  searchRef: createRef<SearchInlineHandle>(),
});

/**
 * Every control the header draws, by the name a person finds it by. Search
 * is drawn by none of the row (DL-578 item 4): its key opens it, and More
 * offers it where the row is tight. The bell is in the sidebar.
 */
const CONTROLS = [
  "Toggle sidebar",
  "Command palette",
  "Open the graph",
  "Spaces",
  "New tab",
  "Settings",
];

function openMore() {
  const more = screen.getByRole("button", { name: "More" });
  act(() => {
    fireEvent.keyDown(more, { key: "Enter" });
  });
  return screen.getByRole("menu");
}

/** The names reachable in one step: the row itself, plus the More menu. */
function reachable(): string[] {
  const named = (el: Element) =>
    el.getAttribute("aria-label") || el.getAttribute("title") || "";
  const row = [
    ...screen.getAllByRole("button").map(named),
    // The open search field, at widths that show it whole.
    ...screen
      .queryAllByRole("textbox")
      .map((i) => i.getAttribute("placeholder") ?? ""),
  ]
    .filter(Boolean)
    .map((n) => n.replace(/ \(.*\)$/, ""));
  const more = screen.queryByRole("button", { name: "More" });
  if (!more) return row;
  const menu = openMore();
  const items = within(menu)
    .getAllByRole("menuitem")
    .map((i) => i.textContent?.trim() ?? "");
  act(() => {
    fireEvent.keyDown(menu, { key: "Escape" });
  });
  const inMenu = CONTROLS.filter((c) =>
    items.some((t) => t.startsWith(c) || t.startsWith(`${c} and`)),
  );
  return [...row, ...inMenu];
}

describe("the desktop header under page zoom", () => {
  // The OS draws the window buttons at a fixed size; a fixed CSS gap would
  // grow and shrink with the page zoom and slide under them.
  it("leaves the macOS window buttons a zoom-proof gap", () => {
    render(<Header {...props()} />);
    const root = screen
      .getByRole("button", { name: "Open the graph" })
      .closest("[data-room]") as HTMLElement;
    expect(root.classList.contains("mac-window-buttons-gap")).toBe(true);
    expect(root.className).not.toMatch(/\bpl-\d/);
  });

  // 1200: a wide window. 400: an 800pt window at 200%. 210: the 420pt
  // minimum at 200%. Content widths, the window-button gap already out.
  for (const [width, room] of [
    [1200, "full"],
    [400, "tight"],
    [300, "minimal"],
    [162, "minimal"],
  ] as const) {
    it(`keeps every control one step away at ${width}px (${room})`, () => {
      setHeaderWidth(width);
      render(<Header {...props()} />);
      expect(
        screen
          .getByRole("button", { name: "Open the graph" })
          .closest("[data-room]")
          ?.getAttribute("data-room"),
      ).toBe(room);
      const found = reachable();
      for (const c of CONTROLS) expect(found, c).toContain(c);
      // The graph and Settings are never behind the menu.
      expect(
        screen.getByRole("button", { name: "Open the graph" }),
      ).toBeTruthy();
      expect(screen.getByTitle("Settings")).toBeTruthy();
    });
  }

  it("runs each overflowed control from the menu", async () => {
    setHeaderWidth(200);
    slots.length = 0;
    const p = props();
    render(<Header {...p} />);
    expect(slots[slots.length - 1]?.triggerHidden).toBe(true);

    // An action that takes focus runs once the menu has closed and let go
    // of focus, which Radix does a task later.
    const choose = async (name: RegExp) => {
      const item = within(openMore()).getByRole("menuitem", { name });
      act(() => {
        fireEvent.click(item);
      });
      await act(async () => {
        await new Promise((r) => setTimeout(r, 0));
      });
    };
    await choose(/Command palette/);
    expect(p.onOpenCommandPalette).toHaveBeenCalledTimes(1);

    await choose(/Spaces and tabs/);
    expect(p.onOpenSpaces).toHaveBeenCalledTimes(1);

    // Search takes the whole row while open, then gives it back.
    await choose(/^Search/);
    const field = screen.getByPlaceholderText(/^Search/);
    expect(document.activeElement).toBe(field);
    expect(screen.queryByTitle("Settings")).toBeNull();
    act(() => {
      fireEvent.keyDown(field, { key: "Escape" });
    });
    expect(screen.getByTitle("Settings")).toBeTruthy();
  });

  it("opens a new tab from the menu", () => {
    setHeaderWidth(200);
    const p = props();
    render(<Header {...p} />);
    const menu = openMore();
    const sub = within(menu).getByRole("menuitem", { name: /New tab/ });
    act(() => {
      fireEvent.keyDown(sub, { key: "ArrowRight" });
    });
    act(() => {
      fireEvent.click(screen.getByRole("menuitem", { name: /^Terminal/ }));
    });
    expect(p.onNew).toHaveBeenCalledTimes(1);
  });

  // 400: an 800pt window at 200%. 470: the same at 170%. Too little room for
  // a space name that is not squeezed to a sliver, so its avatar stands in.
  for (const [width, compact] of [
    [1200, false],
    [SPACE_NAME_WIDTH, false],
    [SPACE_NAME_WIDTH - 1, true],
    [470, true],
    [400, true],
  ] as const) {
    it(`${compact ? "shows" : "does not show"} the space avatar at ${width}px`, () => {
      setHeaderWidth(width);
      slots.length = 0;
      render(<Header {...props()} />);
      const shown = slots.filter((s) => !s.triggerHidden);
      expect(shown.length).toBeGreaterThan(0);
      expect(shown[shown.length - 1]?.compact).toBe(compact);
    });
  }

  // 352: an 800pt window at 200%. With New tab in the row the strip there is
  // ~50px, narrower than one tab; in More it is wide enough for a whole tab.
  for (const [width, inMore] of [
    [1200, false],
    [NEW_TAB_WIDTH, false],
    [NEW_TAB_WIDTH - 1, true],
    [352, true],
  ] as const) {
    it(`offers New tab ${inMore ? "in More" : "in the row"} at ${width}px`, () => {
      setHeaderWidth(width);
      render(<Header {...props()} />);
      expect(screen.queryByTitle("New tab") !== null).toBe(!inMore);
      const more = screen.queryByRole("button", { name: "More" });
      const items = more
        ? within(openMore())
            .getAllByRole("menuitem")
            .map((i) => i.textContent?.trim() ?? "")
        : [];
      expect(items.some((t) => t.startsWith("New tab"))).toBe(inMore);
    });
  }

  it("keeps the whole row and no menu at an ordinary width", () => {
    setHeaderWidth(800);
    render(<Header {...props()} />);
    expect(screen.getByTitle("Command palette")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "More" })).toBeNull();
  });
});

describe("the desktop row without its second search and bell (DL-578 item 4)", () => {
  for (const width of [1200, 800]) {
    it(`draws no search and no bell at ${width}px, and the search's key still opens it`, () => {
      setHeaderWidth(width);
      const p = props();
      render(<Header {...p} />);
      expect(screen.queryByRole("textbox")).toBeNull();
      expect(screen.queryByPlaceholderText(/^Search/)).toBeNull();
      expect(
        screen.queryByRole("button", { name: /Agent notifications/ }),
      ).toBeNull();
      expect(screen.queryByTitle("Search")).toBeNull();
      // The key opens it, and the open field takes the row until it closes.
      act(() => p.searchRef.current?.focus());
      const field = screen.getByPlaceholderText(/^Search/);
      expect(document.activeElement).toBe(field);
      expect(screen.queryByTitle("Settings")).toBeNull();
      act(() => {
        fireEvent.keyDown(field, { key: "Escape" });
      });
      expect(screen.queryByRole("textbox")).toBeNull();
      expect(screen.getByTitle("Settings")).toBeTruthy();
    });
  }

  // DL-604 item 1: the bell is for global things, so it sits at the row's
  // right end, beside the settings gear, at every width the row has. The
  // app's own bell, as the app passes it.
  it.each([
    1200, 400, 300,
  ])("holds the bell beside the settings gear at %ipx", (width) => {
    setHeaderWidth(width);
    render(
      <Header
        {...props()}
        bell={
          <NotificationBell
            onActivate={vi.fn()}
            onActivateLocal={vi.fn()}
            onOpenElsewhere={vi.fn()}
          />
        }
      />,
    );
    const bell = screen.getByRole("button", { name: /^Agent notifications/ });
    const gear = screen.getByTitle("Settings");
    expect(bell.nextElementSibling).toBe(gear);
    // Named for every reader, not only on hover.
    expect(screen.getByRole("button", { name: "Settings" })).toBe(gear);
    expect(gear.getAttribute("aria-label")).toBe("Settings");
    // The sidebar button carries no count of its own: the bell does.
    const sidebar = screen.getByRole("button", { name: "Toggle sidebar" });
    expect(sidebar.querySelector("[data-count-bubble]")).toBeNull();
  });

  it("draws no row at all on the phone (DL-556 item 1)", () => {
    const { container } = render(<Header {...props()} touch />);
    expect(container.innerHTML).toBe("");
  });
});
