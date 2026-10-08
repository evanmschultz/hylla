// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { createRef, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The header pulls in the terminal module, which registers a Tauri event
// listener at IMPORT time, so the shell must exist before any import runs.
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
  (globalThis as Record<string, unknown>).ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

// The page itself is a WebGL canvas; the container around it is what's real.
vi.mock("@/features/graph/GraphPage", () => ({
  default: () => (
    <div data-testid="graph-page">
      <div>
        <canvas data-testid="graph-canvas" />
      </div>
    </div>
  ),
}));

const { installPageMenuGuard } = await import("@/lib/pageMenuGuard");
const { Header } = await import("@/modules/header/Header");
const { StatusBar } = await import("@/modules/statusbar/StatusBar");
const { WorkspaceLayout } = await import("@/app/WorkspaceLayout");
const { FeatureSurface } = await import("@/app/components/FeatureSurface");
const { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } =
  await import("@/components/ui/context-menu");

type Tab = import("@/modules/tabs").Tab;
type SearchInlineHandle = import("@/modules/header").SearchInlineHandle;

let uninstall: () => void = () => {};

beforeEach(() => {
  // jsdom has no layout; the tab strip scrolls the active tab into view.
  Element.prototype.scrollIntoView = () => {};
  uninstall = installPageMenuGuard(document);
});

afterEach(() => {
  uninstall();
  cleanup();
});

/** True when the native menu would open: nothing called preventDefault. */
const nativeMenuOpens = (el: Element) => fireEvent.contextMenu(el);

const terminalTab: Tab = {
  id: 1,
  kind: "terminal",
  spaceId: "default",
  title: "shell",
  paneTree: { kind: "leaf", id: 1 },
  activeLeafId: 1,
};

function renderHeader(searchRef = createRef<SearchInlineHandle>()) {
  return render(
    <Header
      tabs={[terminalTab]}
      activeId={1}
      onSelect={vi.fn()}
      onNew={vi.fn()}
      onNewBlock={vi.fn()}
      onNewPrivate={vi.fn()}
      onNewPreview={vi.fn()}
      onNewEditor={vi.fn()}
      onNewGitGraph={vi.fn()}
      onClose={vi.fn()}
      onPin={vi.fn()}
      onRename={vi.fn()}
      onReorder={vi.fn()}
      onToggleSidebar={vi.fn()}
      onOpenCommandPalette={vi.fn()}
      onOpenGraph={vi.fn()}
      onOpenSettings={vi.fn()}
      onOpenSpaces={vi.fn()}
      spaceSwitcher={() => null}
      searchTarget={null as never}
      searchRef={searchRef}
    />,
  );
}

function renderWorkspace() {
  const dock = (id: string, content: ReactNode) => ({
    id,
    panelRef: { current: null },
    defaultSize: "240px",
    minSize: "160px",
    maxSize: "480px",
    collapsedSize: 0,
    onResize: () => {},
    content,
  });
  return render(
    <WorkspaceLayout
      compact={false}
      drawerOpen={false}
      onDrawerOpenChange={() => {}}
      docked={[
        dock(
          "sidebar-primary",
          <div>
            <ul>
              <li>
                <span data-testid="sidebar-row">a.txt</span>
              </li>
            </ul>
            <input aria-label="Filter files" />
          </div>,
        ),
        dock("sidebar-secondary", <div data-testid="sidebar-2">Hylla</div>),
      ]}
      drawer={null}
      workspace={
        <div>
          <textarea aria-label="Prompt" />
          <div data-testid="empty-editor" />
        </div>
      }
    />,
  );
}

async function renderStatusBar() {
  await act(async () => {
    render(
      <StatusBar
        cwd="/w"
        filePath="/w/a.txt"
        home="/Users/x"
        onCd={() => {}}
        onWorkspaceChange={() => {}}
        onOpenMini={() => {}}
        hasComposer={false}
        privateActive={false}
      />,
    );
  });
}

describe("page menu guard: suppressed deep in every surface", () => {
  it("header: empty chrome and a nested icon", () => {
    const { container } = renderHeader();
    const chrome = container.querySelector("[data-tauri-drag-region]");
    const icon = container.querySelector("button svg");
    expect(chrome).not.toBeNull();
    expect(icon).not.toBeNull();
    expect(nativeMenuOpens(chrome as Element)).toBe(false);
    expect(nativeMenuOpens(icon as Element)).toBe(false);
  });

  it("sidebar: a row inside a docked panel", () => {
    renderWorkspace();
    expect(nativeMenuOpens(screen.getByTestId("sidebar-row"))).toBe(false);
    expect(nativeMenuOpens(screen.getByTestId("sidebar-2"))).toBe(false);
  });

  it("pane gap: the resize handle between panels", () => {
    const { container } = renderWorkspace();
    const gap = container.querySelector('[data-slot="resizable-handle"]');
    expect(gap).not.toBeNull();
    expect(nativeMenuOpens(gap as Element)).toBe(false);
  });

  it("empty editor area", () => {
    renderWorkspace();
    expect(nativeMenuOpens(screen.getByTestId("empty-editor"))).toBe(false);
  });

  it("status bar: a nested element", async () => {
    await renderStatusBar();
    const deep = document.querySelector("footer > div > *");
    expect(deep).not.toBeNull();
    expect(nativeMenuOpens(deep as Element)).toBe(false);
  });

  it("graph container: the canvas inside the feature surface", async () => {
    await act(async () => {
      render(<FeatureSurface kind="graph" />);
    });
    const canvas = await screen.findByTestId("graph-canvas");
    expect(canvas.closest('[data-feature-surface="graph"]')).not.toBeNull();
    expect(nativeMenuOpens(canvas)).toBe(false);
  });

  it("body outside the React root", () => {
    expect(nativeMenuOpens(document.body)).toBe(false);
  });
});

describe("page menu guard: text fields keep Cut/Copy/Paste", () => {
  it("the header search field", () => {
    // The row draws no search until its key opens it (DL-578 item 4).
    const searchRef = createRef<SearchInlineHandle>();
    const { container } = renderHeader(searchRef);
    act(() => searchRef.current?.focus());
    const field = container.querySelector("input");
    expect(field).not.toBeNull();
    expect(nativeMenuOpens(field as Element)).toBe(true);
  });

  it("an input inside the sidebar and a textarea in the workspace", () => {
    renderWorkspace();
    expect(nativeMenuOpens(screen.getByLabelText("Filter files"))).toBe(true);
    expect(nativeMenuOpens(screen.getByLabelText("Prompt"))).toBe(true);
  });

  it("a child of a contenteditable editor", () => {
    const { container } = render(
      <div contentEditable="true" suppressContentEditableWarning>
        <span data-testid="line">fn main() {"{}"}</span>
      </div>,
    );
    expect(container).not.toBeNull();
    expect(nativeMenuOpens(screen.getByTestId("line"))).toBe(true);
  });
});

describe("page menu guard: selected readable text keeps Copy", () => {
  // jsdom lays nothing out, so the selection's one line box is given here:
  // 100 x 20 px at the top left of the page.
  const lineBox = { left: 0, top: 0, right: 100, bottom: 20 };
  let rects: PropertyDescriptor | undefined;
  beforeEach(() => {
    rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
    Object.defineProperty(Range.prototype, "getClientRects", {
      configurable: true,
      value: () => [lineBox],
    });
  });
  afterEach(() => {
    if (rects) Object.defineProperty(Range.prototype, "getClientRects", rects);
    else
      delete (Range.prototype as { getClientRects?: unknown }).getClientRects;
    document.getSelection()?.removeAllRanges();
  });

  function selectAll(el: Element) {
    const range = document.createRange();
    range.selectNodeContents(el);
    const sel = document.getSelection();
    sel?.removeAllRanges();
    sel?.addRange(range);
  }

  const clickAt = (el: Element, x: number, y: number) =>
    fireEvent.contextMenu(el, { clientX: x, clientY: y });

  function renderReadable() {
    return render(
      <div>
        <div data-readable="">
          <p data-testid="body">A card's body.</p>
          <p data-testid="other">More text.</p>
        </div>
        <p data-testid="outside">Board chrome.</p>
      </div>,
    );
  }

  it("a right-click on the selected text opens the native menu", () => {
    renderReadable();
    selectAll(screen.getByTestId("body"));
    expect(clickAt(screen.getByTestId("body"), 50, 10)).toBe(true);
  });

  it("a right-click beside the selection is still suppressed", () => {
    renderReadable();
    selectAll(screen.getByTestId("body"));
    expect(clickAt(screen.getByTestId("other"), 50, 40)).toBe(false);
  });

  it("a right-click on readable text with nothing selected is suppressed", () => {
    renderReadable();
    expect(clickAt(screen.getByTestId("body"), 50, 10)).toBe(false);
  });

  it("selected text outside a readable region is suppressed", () => {
    renderReadable();
    selectAll(screen.getByTestId("outside"));
    expect(clickAt(screen.getByTestId("outside"), 50, 10)).toBe(false);
  });
});

describe("page menu guard: component menus still open", () => {
  it("the tab menu opens from the tab's label", async () => {
    renderHeader();
    const label = screen.getByText("shell");
    fireEvent.contextMenu(label);
    const menu = await screen.findByRole("menu");
    expect(menu.textContent).toContain("Rename");
  });

  it("the explorer's pattern: capture on a row, menu on the trigger", async () => {
    const seen = vi.fn();
    render(
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div
            onContextMenuCapture={(e) =>
              seen((e.target as HTMLElement).dataset.fsPath)
            }
          >
            <div data-fs-path="/w/a.txt">
              <span data-testid="explorer-row">a.txt</span>
            </div>
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent>
          <ContextMenuItem>Rename file</ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>,
    );
    fireEvent.contextMenu(screen.getByTestId("explorer-row"));
    expect(seen).toHaveBeenCalledTimes(1);
    const menu = await screen.findByRole("menu");
    expect(menu.textContent).toContain("Rename file");
  });
});
