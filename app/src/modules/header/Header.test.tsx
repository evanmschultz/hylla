// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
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
  // jsdom ships no ResizeObserver; the header measures itself on mount.
  (globalThis as Record<string, unknown>).ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

const { Header } = await import("./Header");

afterEach(cleanup);

/**
 * The graph's only always-visible route. The sidebar rail disappears with a
 * collapsed sidebar and the palette entry is invisible until summoned, so this
 * button is what makes the feature findable at all.
 */
describe("Header graph entry point", () => {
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
    onActivateAgent: vi.fn(),
    onActivateLocalAgent: vi.fn(),
    onOpenSettings: vi.fn(),
    onOpenSpaces: vi.fn(),
    spaceSwitcher: () => null,
    searchTarget: null as never,
    searchRef: createRef<SearchInlineHandle>(),
  });

  it("offers a named graph button that opens the graph", () => {
    const p = props();
    render(<Header {...p} />);

    // Named for the action, not the panel: the sidebar rail's "Graph" toggle
    // switches a panel, and one name must not mean two things.
    const button = screen.getByRole("button", { name: "Open the graph" });
    fireEvent.click(button);

    expect(p.onOpenGraph).toHaveBeenCalledTimes(1);
    // The palette must not be what answers this click.
    expect(p.onOpenCommandPalette).not.toHaveBeenCalled();
  });
});
