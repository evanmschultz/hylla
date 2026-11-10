// @vitest-environment jsdom

import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  acts,
  boot,
  endTest,
  expectNoticeFrom,
  FULL,
  LONG,
  noticeShowing,
  press,
  type Sweep,
  settledBoard,
  showApplets,
  stubPage,
  sweep,
} from "./boot.test-support";

vi.mock("react-dom/client", async (original) =>
  (await import("./boot.test-support")).recordRoots(
    await original<typeof import("react-dom/client")>(),
  ),
);
vi.mock("@tanstack/react-virtual", async () => {
  return (await import("./boot.test-support")).allRows;
});

beforeEach(() => void stubPage());
afterEach(endTest);

const SWEEP_TIME = 600_000;
const sidebar = () =>
  screen.queryByRole("complementary", { name: "Workspace" });
const popover = (name: string) => () =>
  screen.queryByText(name)?.closest("[data-radix-popper-content-wrapper]") ??
  null;

const expectAllActed = (seen: Sweep, least: number) => {
  expect(seen.visited).toBeGreaterThanOrEqual(least);
  expect(seen.silent).toEqual([]);
  expect(seen.alerted).toEqual([]);
  expect(seen.unreachable).toEqual([]);
};

/** What the sweep's readings rest on: each kind of control, planted for real. */
describe("the sweep itself", () => {
  type Wire = (button: HTMLButtonElement, host: HTMLElement) => void;
  const place = () => document.querySelector("[data-planted]");
  const plant = (wire: Wire) => async () => {
    const host = document.createElement("section");
    host.setAttribute("data-planted", "");
    const button = document.createElement("button");
    button.textContent = "Planted";
    host.append(button);
    wire(button, host);
    document.body.append(host);
  };
  const line = (words: string, attrs: Record<string, string> = {}) => {
    const p = document.createElement("p");
    p.textContent = words;
    for (const [k, v] of Object.entries(attrs)) p.setAttribute(k, v);
    return p;
  };

  const SILENT: [string, Wire][] = [
    ["does nothing", () => {}],
    [
      "changes only its own look and words",
      (b) => {
        b.onclick = () => {
          b.setAttribute("aria-pressed", "true");
          b.className = "lit";
          b.textContent = "Pressed";
        };
      },
    ],
    [
      "does nothing beside a notice that is always there",
      (_b, host) => {
        host.append(
          line("Some controls are not in this demo", { role: "status" }),
        );
      },
    ],
    [
      "only moves a highlight elsewhere",
      (b, host) => {
        const other = line("Another row", { "aria-selected": "false" });
        host.append(other);
        b.onclick = () => {
          other.setAttribute("aria-selected", "true");
          other.className = "lit";
        };
      },
    ],
    [
      "only tells a screen reader",
      (b, host) => {
        const said = line("", { class: "sr-only" });
        host.append(said);
        b.onclick = () => {
          said.textContent = "Opened";
        };
      },
    ],
    [
      "flashes something that goes away",
      (b, host) => {
        b.onclick = () => {
          const busy = line("Working");
          host.append(busy);
          setTimeout(() => busy.remove(), 50);
        };
      },
    ],
  ];

  it.each(SILENT)(
    "reports a control that %s as silent",
    async (_what, wire) => {
      const seen = await sweep(`${FULL}baseline`, place, plant(wire));
      expect(seen.visited).toBe(1);
      expect(seen.silent).toEqual(["Planted"]);
    },
    SWEEP_TIME,
  );

  const ACTING: [string, Wire][] = [
    [
      "changes the page elsewhere",
      (b, host) => {
        b.onclick = () => host.append(line("Something new"));
      },
    ],
    [
      "raises the notice",
      (b, host) => {
        b.onclick = () =>
          host.append(line("Not in this demo", { role: "status" }));
      },
    ],
  ];

  it.each(ACTING)(
    "does not report a control that %s",
    async (_what, wire) => {
      const seen = await sweep(`${FULL}baseline`, place, plant(wire));
      expect(seen.visited).toBe(1);
      expect(seen.silent).toEqual([]);
    },
    SWEEP_TIME,
  );

  it(
    "reports a control that raises an alert",
    async () => {
      const seen = await sweep(
        `${FULL}baseline`,
        place,
        plant((b, host) => {
          b.onclick = () => host.append(line("It broke", { role: "alert" }));
        }),
      );
      expect(seen.alerted).toEqual(["Planted"]);
    },
    SWEEP_TIME,
  );
});

/** No visible control may do nothing: every one acts or says it cannot. */
describe("every control in", () => {
  it("a settled page shows no notice before anything is pressed", async () => {
    await boot(`${FULL}baseline`);
    await settledBoard();
    expect(noticeShowing()).toBe(false);
  });

  it.each([
    ["the desktop baseline", `${FULL}baseline`, 15],
    [
      "the phone with its drawer shut",
      "?device=iphone&orient=portrait&shot=drawer-shut",
      4,
    ],
  ])(
    "%s acts or says so",
    async (_where, query, least) => {
      expectAllActed(await sweep(query), least);
    },
    SWEEP_TIME,
  );

  it.each([
    ["Files", `${FULL}files`, 6],
    ["Source Control", `${FULL}source-control`, 3],
  ])(
    "the %s panel acts or says so",
    async (_panel, query, least) => {
      expectAllActed(await sweep(query, sidebar), least);
    },
    SWEEP_TIME,
  );

  it(
    "the Applets panel acts or says so",
    async () => {
      const applets = () => screen.queryByRole("region", { name: "Applets" });
      expectAllActed(await sweep(`${FULL}baseline`, applets, showApplets), 2);
    },
    SWEEP_TIME,
  );

  it(
    "the open project picker acts or says so",
    async () => {
      const scope = popover("Projects");
      const seen = await sweep(`${FULL}baseline`, scope, async () => {
        press(screen.getByTestId("project-picker"));
        await screen.findByText("Projects", {}, LONG);
      });
      expectAllActed(seen, 3);
    },
    SWEEP_TIME,
  );

  it(
    "the open Spaces list acts or says so",
    async () => {
      const scope = popover("New space");
      const seen = await sweep(`${FULL}baseline`, scope, async () => {
        press(screen.getByTestId("space-switcher"));
        await screen.findByText("New space", {}, LONG);
      });
      expectAllActed(seen, 2);
    },
    SWEEP_TIME,
  );
});

describe("the Header's own controls", () => {
  it.each([
    "Settings",
    "Toggle sidebar",
    "Open the graph",
  ])("%s acts or says so", async (name) => {
    await boot(`${FULL}baseline`);
    await settledBoard();
    expect(await acts(screen.getAllByRole("button", { name })[0])).toBe(true);
  });
});

/**
 * A row's own highlight moves when it is pressed, so only what the demo does
 * with `onOpenFile` and `onOpenDiff` can pass these.
 */
describe("opening from a panel", () => {
  it("a file row in Files opens it or says so", async () => {
    await boot(`${FULL}files`);
    await settledBoard();
    const row = document.querySelector("[data-fs-path]:not([aria-expanded])");
    if (!row) throw new Error("no file row in Files");
    expect(await acts(row)).toBe(true);
  });

  it("a changed file in Source Control opens its diff or says so", async () => {
    await boot(`${FULL}source-control`);
    await settledBoard();
    const list = await screen.findByRole(
      "grid",
      { name: "Changed files" },
      LONG,
    );
    const row = within(list)
      .getAllByRole("button")
      .find(
        (b) =>
          !b.hasAttribute("aria-label") && /\.\w+/.test(b.textContent ?? ""),
      );
    if (!row) throw new Error("no changed file in Source Control");
    expect(await acts(row)).toBe(true);
  });
});

describe("the helper window", () => {
  const helper = async () => {
    await boot(`${FULL}helper-open`);
    await waitFor(
      () =>
        expect(document.querySelector("[data-ai-mini-window]")).not.toBeNull(),
      LONG,
    );
    const win = document.querySelector<HTMLElement>("[data-ai-mini-window]");
    if (!win) throw new Error("the helper window did not mount");
    return win;
  };

  it("has no box a person can type in", async () => {
    const win = await helper();
    const boxes = within(win)
      .queryAllByRole("textbox")
      .filter((b) => !(b as HTMLTextAreaElement).disabled);
    expect(boxes).toEqual([]);
  });

  it("draws a conversation that says DEMO and claims nothing", async () => {
    const win = await helper();
    // No leading boundary: the session title runs straight into the first message.
    await waitFor(() => expect(win.textContent).toMatch(/DEMO\b/), LONG);
    expect(win.textContent).not.toMatch(/\bDone\b/);
    expect(win.textContent).not.toMatch(/A settings request is on your board/);
  });

  it("a new session's suggestions are never silent", async () => {
    const win = await helper();
    press(within(win).getByTitle("Switch session"));
    press(await screen.findByRole("menuitem", { name: "New session" }, LONG));
    await waitFor(() =>
      expect(
        screen.queryByRole("menuitem", { name: "New session" }),
      ).toBeNull(),
    );
    const suggestion = within(win).queryByRole("button", {
      name: /Summarize buffer/,
    });
    if (suggestion) await expectNoticeFrom(suggestion);
    else expect(win.textContent).toMatch(/DEMO\b/);
  });
});
