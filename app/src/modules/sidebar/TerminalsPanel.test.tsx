// @vitest-environment jsdom

import type { Tab } from "@/modules/tabs/lib/useTabs";
import { roleOf } from "@/styles/textRole.test-support";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// Leaf id to the shell it runs; a leaf absent here has no shell yet.
const shells = new Map<number, number>();
const reads = {
  of: (leaf: number) => shells.get(leaf) ?? null,
  subscribe: () => () => {},
};

/** The devices on the link, and who last used each terminal. */
const link = {
  live: [] as { connection: number; deviceId: string; label: string }[],
  owners: new Map<number, unknown>(),
};
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: { id?: number }) => {
    if (cmd === "remote_connections") return link.live;
    if (cmd === "terminal_owner")
      return link.owners.get(args?.id ?? -1) ?? null;
    return null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async () => () => {},
}));

import { SIDEBAR_PANELS } from "./panels";
import { TerminalsPanel } from "./TerminalsPanel";
import { TERMINALS_VIEW } from "./types";

afterEach(() => {
  cleanup();
  shells.clear();
  link.live = [];
  link.owners.clear();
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
  // Restored with its live shell and not shown yet: a paired phone already
  // lists that shell, so this list must name it before the tab is opened.
  {
    id: 6,
    kind: "terminal",
    spaceId: "s",
    title: "shell",
    customTitle: "logs",
    cold: true,
    paneTree: { kind: "leaf", id: 60, pty: 9 },
    activeLeafId: 60,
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
    const title = screen.getByRole("heading", { name: "Terminals" });
    // A panel's title, the same size as every other panel's (DL-598 item 2).
    expect([roleOf(title), title.hasAttribute("data-panel-title")]).toEqual([
      "panel",
      true,
    ]);
    const rows = [
      ...screen.getByTestId("sidebar-terminals").querySelectorAll("li button"),
    ];
    // Terminals only, in tab order; a split tab names each of its shells, and
    // one whose shell has not started carries no phone name.
    // The same words the phone's list uses, so one terminal is found on both.
    expect(
      rows.map((b) =>
        [...b.querySelectorAll("span")]
          .filter((s) => s.childElementCount === 0)
          .map((s) => s.textContent),
      ),
    ).toEqual([
      ["hylla", "Terminal 1"],
      ["build", "Terminal 4, Terminal 6", "On screen"],
      ["shell"],
      ["logs", "Terminal 9"],
    ]);
    expect(document.body.textContent).not.toMatch(/desktop \d/);
    expect(rows[1].getAttribute("aria-current")).toBe("page");
    expect(rows[0].getAttribute("aria-current")).toBeNull();

    fireEvent.click(rows[0]);
    expect(onPick).toHaveBeenCalledWith(2);
  });

  it("says who is in a terminal while a phone is on the link, in the phone list's words", async () => {
    shells.set(20, 1);
    shells.set(30, 4);
    link.live = [{ connection: 7, deviceId: "d", label: "iPhone" }];
    const phone = { device: "iPhone", connection: 7 };
    const mac = { device: "this Mac", connection: 0 };
    link.owners.set(1, { pty: 1, holder: null, holdMs: 400, owner: phone });
    link.owners.set(4, { pty: 4, holder: null, holdMs: 400, owner: mac });
    render(
      <TerminalsPanel
        tabs={tabs}
        activeId={3}
        onPick={vi.fn()}
        onNew={vi.fn()}
        shells={reads}
      />,
    );
    expect(await screen.findByText("iPhone has control")).toBeTruthy();
    // This computer's own terminal is the reader's.
    expect(await screen.findByText("Yours")).toBeTruthy();
  });

  it("says nothing about who is in a terminal no other device can reach", async () => {
    shells.set(20, 1);
    link.owners.set(1, {
      pty: 1,
      holder: null,
      holdMs: 400,
      owner: { device: "this Mac", connection: 0 },
    });
    render(
      <TerminalsPanel
        tabs={tabs}
        activeId={2}
        onPick={vi.fn()}
        onNew={vi.fn()}
        shells={reads}
      />,
    );
    await screen.findByText("Terminal 1");
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByTestId("session-word")).toBeNull();
  });

  /**
   * A row whose tab is called what a paired device calls it says the name
   * once: the same words twice read as two terminals. The hint about the grey
   * name is said only while a grey name is on screen; with none, it explains
   * nothing the reader can see.
   */
  it("says a name once where both are the same, and hints at the grey name only beside one", () => {
    shells.set(20, 1);
    const same = [
      {
        id: 7,
        kind: "terminal",
        spaceId: "s",
        title: "shell",
        sessionTitle: "Terminal 1",
        paneTree: leaf(20),
        activeLeafId: 20,
      },
    ] as unknown as Tab[];
    const hint = "The grey name is what a paired device calls it.";
    const { unmount } = render(
      <TerminalsPanel
        tabs={same}
        activeId={0}
        onPick={vi.fn()}
        onNew={vi.fn()}
        shells={reads}
      />,
    );
    const row = screen
      .getByTestId("sidebar-terminals")
      .querySelector("li button");
    const words = [...(row?.querySelectorAll("span") ?? [])]
      .filter((s) => s.childElementCount === 0)
      .map((s) => s.textContent);
    const hintAlone = screen.queryByText(hint);
    unmount();

    render(
      <TerminalsPanel
        tabs={tabs}
        activeId={0}
        onPick={vi.fn()}
        onNew={vi.fn()}
        shells={reads}
      />,
    );

    expect([words, hintAlone, screen.queryByText(hint) !== null]).toEqual([
      ["Terminal 1"],
      null,
      true,
    ]);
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
