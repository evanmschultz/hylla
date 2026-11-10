// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  COMPACT_QUERY,
  type DockedSidebar,
  useCompactLayout,
  useSidebarDrawer,
  WorkspaceLayout,
} from "./WorkspaceLayout";

type Listener = () => void;

/** A viewport whose width the test moves, as the phone rotating would. */
function stubViewport(initialCompact: boolean) {
  let compact = initialCompact;
  const listeners = new Set<Listener>();
  vi.stubGlobal("matchMedia", (query: string) => ({
    get matches() {
      return query === COMPACT_QUERY ? compact : false;
    },
    media: query,
    onchange: null,
    addEventListener: (_: string, fn: Listener) => listeners.add(fn),
    removeEventListener: (_: string, fn: Listener) => listeners.delete(fn),
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }));
  return (next: boolean) => {
    compact = next;
    act(() => {
      for (const fn of listeners) fn();
    });
  };
}

function dock(id: string, content: ReactNode): DockedSidebar {
  return {
    id,
    panelRef: { current: null },
    defaultSize: "240px",
    minPx: 160,
    maxSize: "480px",
    collapsedSize: 0,
    onResize: () => {},
    onSizedByPerson: () => {},
    wantedPx: () => 240,
    openByPerson: () => true,
    content,
  };
}

function Harness({
  onDockedToggle,
  primarySide = "left",
}: {
  onDockedToggle: () => void;
  primarySide?: "left" | "right";
}) {
  const compact = useCompactLayout();
  const { drawerOpen, setDrawerOpen, toggleSidebar, closeDrawerAfter } =
    useSidebarDrawer(compact, onDockedToggle);
  const [opened, setOpened] = useState<string | null>(null);
  const openFile = closeDrawerAfter((path: string) => setOpened(path));
  const files = (
    <button type="button" onClick={() => openFile("/w/a.txt")}>
      a.txt
    </button>
  );
  const primary = dock("sidebar-primary", files);
  const secondary = dock("sidebar-secondary", <div>Hylla</div>);
  return (
    <>
      <button type="button" onClick={toggleSidebar}>
        Toggle sidebar
      </button>
      <WorkspaceLayout
        compact={compact}
        drawerOpen={drawerOpen}
        onDrawerOpenChange={setDrawerOpen}
        docked={
          primarySide === "left" ? [primary, secondary] : [secondary, primary]
        }
        drawer={files}
        workspace={<div data-testid="surface">{opened ?? "shell"}</div>}
      />
    </>
  );
}

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const phoneBuild = () => vi.stubEnv("MODE", "mobile");

describe("desktop build at phone width", () => {
  // A narrow desktop window is still the desktop app: no drawer, no phone chrome.
  it("400px keeps the resizable layout and the toggle never opens a drawer", () => {
    stubViewport(true);
    const docked = vi.fn();
    const { container } = render(<Harness onDockedToggle={docked} />);

    expect(
      container.querySelector('[data-slot="resizable-handle"]'),
    ).not.toBeNull();
    expect(screen.getByText("a.txt")).toBeTruthy();
    fireEvent.click(screen.getByText("Toggle sidebar"));
    expect(docked).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("useCompactLayout is false in the desktop build whatever the width", () => {
    stubViewport(true);
    let seen: boolean | null = null;
    function Probe() {
      seen = useCompactLayout();
      return null;
    }
    render(<Probe />);
    expect(seen).toBe(false);
  });
});

describe("WorkspaceLayout", () => {
  it("compact: the sidebar is a closed Sheet; the header toggle opens it; opening a file closes it", async () => {
    phoneBuild();
    stubViewport(true);
    const docked = vi.fn();
    const { container } = render(<Harness onDockedToggle={docked} />);

    expect(screen.getByTestId("surface").textContent).toBe("shell");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText("a.txt")).toBeNull();
    expect(
      container.querySelector('[data-slot="resizable-handle"]'),
    ).toBeNull();

    fireEvent.click(screen.getByText("Toggle sidebar"));
    const drawer = await screen.findByRole("dialog");
    expect(drawer.getAttribute("data-side")).toBe("left");
    expect(drawer.contains(screen.getByText("a.txt"))).toBe(true);
    expect(docked).not.toHaveBeenCalled();

    fireEvent.click(screen.getByText("a.txt"));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByTestId("surface").textContent).toBe("/w/a.txt");
  });

  it("desktop width renders the resizable layout unchanged", () => {
    stubViewport(false);
    const docked = vi.fn();
    const { container } = render(<Harness onDockedToggle={docked} />);

    const group = container.querySelector(
      '[data-slot="resizable-panel-group"]',
    );
    expect(group).not.toBeNull();
    const panels = group?.querySelectorAll('[data-slot="resizable-panel"]');
    expect(panels?.length).toBe(3);
    expect(panels?.[0]?.contains(screen.getByText("a.txt"))).toBe(true);
    expect(panels?.[1]?.contains(screen.getByTestId("surface"))).toBe(true);
    expect(panels?.[2]?.contains(screen.getByText("Hylla"))).toBe(true);
    expect(
      container.querySelector('[data-slot="resizable-handle"]'),
    ).not.toBeNull();

    fireEvent.click(screen.getByText("Toggle sidebar"));
    expect(docked).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("the phone build stays compact in landscape, past the breakpoint", () => {
    phoneBuild();
    stubViewport(false);
    let seen: boolean | null = null;
    function Probe() {
      seen = useCompactLayout();
      return null;
    }
    render(<Probe />);
    expect(seen).toBe(true);
  });

  // The side is the declaration's. Nothing in the JSX order decides it.
  it("a declared right-hand primary puts the workspace between the two", () => {
    stubViewport(false);
    const { container } = render(
      <Harness onDockedToggle={() => {}} primarySide="right" />,
    );
    const panels = container.querySelectorAll('[data-slot="resizable-panel"]');
    expect(panels.length).toBe(3);
    expect(panels[0]?.contains(screen.getByText("Hylla"))).toBe(true);
    expect(panels[2]?.contains(screen.getByText("a.txt"))).toBe(true);
  });

  it("swapping sides moves each sidebar without drawing its content anew", () => {
    stubViewport(false);
    const { container, rerender } = render(
      <Harness onDockedToggle={() => {}} primarySide="left" />,
    );
    const files = screen.getByText("a.txt");
    const hylla = screen.getByText("Hylla");
    rerender(<Harness onDockedToggle={() => {}} primarySide="right" />);
    const panels = container.querySelectorAll('[data-slot="resizable-panel"]');
    expect(panels[0]?.contains(screen.getByText("Hylla"))).toBe(true);
    expect(panels[2]?.contains(screen.getByText("a.txt"))).toBe(true);
    expect(screen.getByText("a.txt")).toBe(files);
    expect(screen.getByText("Hylla")).toBe(hylla);
  });

  it("crossing the breakpoint keeps the workspace mounted", () => {
    phoneBuild();
    const resize = stubViewport(false);
    render(<Harness onDockedToggle={() => {}} />);
    const before = screen.getByTestId("surface");
    resize(true);
    expect(screen.getByTestId("surface")).toBe(before);
    resize(false);
    expect(screen.getByTestId("surface")).toBe(before);
  });
});
