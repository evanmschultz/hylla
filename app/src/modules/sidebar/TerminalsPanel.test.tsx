// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Tab } from "@/modules/tabs/lib/useTabs";

// Leaf id to the shell it runs; a leaf absent here has no shell yet.
const shells = new Map<number, number>();
const reads = {
  of: (leaf: number) => shells.get(leaf) ?? null,
  subscribe: () => () => {},
};

import { SIDEBAR_PANELS } from "./panels";
import { TerminalsPanel } from "./TerminalsPanel";
import { TERMINALS_VIEW } from "./types";

afterEach(() => {
  cleanup();
  shells.clear();
});

const leaf = (id: number) => ({ kind: "leaf" as const, id });
const tabs = [
  { id: 1, kind: "home", spaceId: "s", title: "Welcome" },
  {
    id: 2,
    kind: "terminal",
    spaceId: "s",
    title: "shell",
    cwd: "/Users/me/hylla",
    paneTree: leaf(20),
    activeLeafId: 20,
  },
  {
    id: 3,
    kind: "terminal",
    spaceId: "s",
    title: "shell",
    customTitle: "build",
    paneTree: { kind: "split", dir: "row", children: [leaf(30), leaf(31)] },
    activeLeafId: 30,
  },
  { id: 4, kind: "editor", spaceId: "s", title: "a.ts", path: "/a.ts" },
  {
    id: 5,
    kind: "terminal",
    spaceId: "s",
    title: "shell",
    cold: true,
    paneTree: leaf(50),
    activeLeafId: 50,
  },
] as unknown as Tab[];

describe("the desktop's list of terminals", () => {
  it("is a Workspace sidebar panel, by the id the phone's list uses", () => {
    const row = SIDEBAR_PANELS.find((p) => p.id === TERMINALS_VIEW);
    expect(row).toMatchObject({ label: "Terminals", group: "primary" });
  });

  it("lists every terminal by its tab's name and the phone's name for it", () => {
    shells.set(20, 1);
    shells.set(30, 4);
    shells.set(31, 6);
    const onPick = vi.fn();
    render(
      <TerminalsPanel
        tabs={tabs}
        activeId={3}
        onPick={onPick}
        onNew={vi.fn()}
        shells={reads}
      />,
    );
    expect(screen.getByRole("heading", { name: "Terminals" })).toBeTruthy();
    const rows = [
      ...screen.getByTestId("sidebar-terminals").querySelectorAll("li button"),
    ];
    // Terminals only, in tab order; a split tab names each of its shells, and
    // one whose shell has not started carries no phone name.
    expect(
      rows.map((b) =>
        [...b.querySelectorAll("span")].map((s) => s.textContent),
      ),
    ).toEqual([
      ["hylla", "desktop 1"],
      ["build", "desktop 4, desktop 6"],
      ["shell"],
    ]);
    expect(rows[1].getAttribute("aria-current")).toBe("page");
    expect(rows[0].getAttribute("aria-current")).toBeNull();

    fireEvent.click(rows[0]);
    expect(onPick).toHaveBeenCalledWith(2);
  });

  it("says so when there is none, and starts one", () => {
    const onNew = vi.fn();
    render(
      <TerminalsPanel
        tabs={[]}
        activeId={0}
        onPick={vi.fn()}
        onNew={onNew}
        shells={reads}
      />,
    );
    expect(screen.getByText("None yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "New terminal" }));
    expect(onNew).toHaveBeenCalledTimes(1);
  });
});
