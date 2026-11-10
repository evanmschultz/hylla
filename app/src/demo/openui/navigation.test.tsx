// @vitest-environment jsdom

import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  alerts,
  allBranches,
  BRANCH_IDS,
  boot,
  demoKept,
  endTest,
  escapeRe,
  FULL,
  firstLine,
  LONG,
  labelWords,
  pick,
  pinButtons,
  press,
  quizIn,
  rail,
  setLinks,
  showApplets,
  stubPage,
  unpinButtons,
} from "./boot.test-support";
import {
  BOARDS,
  changedOf,
  filesOf,
  pathTo,
  projectOf,
  STANDALONE_APPLET,
} from "./fixture";
import { readScene } from "./scene";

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

/** Frames with the drawer open and the picker shut: the picker is in there. */
const TOUCH_DRAWER = [
  ["iPhone portrait", "?device=iphone&orient=portrait&shot=picker-closed"],
  ["iPad compact", "?device=ipad&orient=compact&shot=picker-closed"],
] as const;

/** Every shot the capture script opens; its file name is read from the label. */
const CAPTURED = [
  ...[
    "baseline",
    "picker-open",
    "picker-closed",
    "files",
    "source-control",
    "spaces",
    "before-pin",
    "after-pin",
    "board-setting",
    "cross-link",
    "openui-intent",
    "helper-closed",
    "helper-open",
    "appearance-applied",
  ].map((shot) => `${FULL}${shot}`),
  "?device=iphone&orient=portrait&shot=picker-open",
  "?device=iphone&orient=portrait&shot=picker-closed",
  "?device=iphone&orient=portrait&shot=drawer-shut",
  "?device=ipad&orient=portrait&shot=picker-open",
  "?device=ipad&orient=portrait&shot=picker-closed",
  "?device=ipad&orient=compact&shot=picker-open",
  "?device=ipad&orient=compact&shot=picker-closed",
];

describe("what the capture script reads", () => {
  it("every captured shot mounts and its label's third part is the state", async () => {
    let seen = 0;
    for (const query of CAPTURED) {
      await boot(query);
      const parts = firstLine().split(" · ");
      expect(parts, query).toHaveLength(5);
      expect(parts[0], query).toBe("DEMO");
      expect(parts[1], query).toMatch(/^P\d$/);
      expect(parts[2], query).toBe(readScene(query).shot.state);
      expect(alerts(), query).toEqual([]);
      seen += 1;
    }
    expect(seen).toBe(21);
  });
});

describe("opening the page with little or nothing in the URL", () => {
  it("no query draws the desktop baseline", async () => {
    await boot("");
    expect(firstLine()).toBe("DEMO · P5 · baseline · Desktop · landscape");
    expect(alerts()).toEqual([]);
  });

  it.each([
    ["?device=iphone", "DEMO · P1 · picker-open · iPhone · portrait"],
    ["?device=ipad", "DEMO · P1 · picker-open · iPad · portrait"],
  ])("%s draws that device's first shot", async (query, line) => {
    await boot(query);
    expect(firstLine()).toBe(line);
    expect(alerts()).toEqual([]);
  });
});

describe("selecting each branch on screen", () => {
  it("draws that project's own board, and no other project's", async () => {
    await boot(`${FULL}baseline`);
    let seen = 0;
    for (const id of allBranches()) {
      await pick(id);
      const project = projectOf(id);
      await screen.findByRole(
        "button",
        { name: `${project.name} board settings` },
        LONG,
      );
      const board = BOARDS[project.id];
      const hidden = new Set(
        board.columns.filter((c) => c.hidden).map((c) => c.name),
      );
      const open = board.free_cards.find(
        (c) => c.column !== "done" && !hidden.has(c.column),
      );
      if (open) {
        await screen.findByRole(
          "button",
          { name: new RegExp(`^Open ${escapeRe(open.title)}`) },
          LONG,
        );
      }
      // Every other project's, not only the last one's: two projects sharing
      // a board need not sit side by side in the tree.
      const drawn = screen
        .queryAllByRole("button", { name: /^Open / })
        .map((b) => b.getAttribute("aria-label") ?? "");
      for (const [owner, other] of Object.entries(BOARDS)) {
        if (owner === project.id) continue;
        for (const card of other.free_cards) {
          expect(
            drawn.filter((name) => name.startsWith(`Open ${card.title}`)),
            `${owner}'s ${card.title} is on ${project.name}'s board`,
          ).toEqual([]);
        }
      }
      expect(alerts(), id).toEqual([]);
      seen += 1;
    }
    expect(seen).toBe(BRANCH_IDS.length);
  });
});

describe("Files and Source Control", () => {
  const baseName = (path: string) => path.split("/").pop() ?? path;
  // The row's own path, never its words: a substring would let "art" pass on
  // a row named "chart".
  const onScreen = () =>
    [...document.querySelectorAll("[data-fs-path]")].map((el) =>
      baseName(el.getAttribute("data-fs-path") ?? ""),
    );

  it("the explorer draws the fixture's rows in this harness", async () => {
    await boot(`${FULL}files`);
    await waitFor(() => expect(onScreen().length).toBeGreaterThan(0), LONG);
  });

  const expectFilesFollow = async () => {
    let previous: string[] = [];
    let seen = 0;
    for (const id of allBranches()) {
      await pick(id);
      const root = projectOf(id).root;
      const want = filesOf(id, root).map((e) => e.name);
      expect(want.length).toBeGreaterThan(0);
      await waitFor(() => {
        const shown = onScreen();
        for (const name of want) {
          expect(shown, `${name} missing on ${id}`).toContain(name);
        }
        for (const name of previous.filter((n) => !want.includes(n))) {
          expect(shown, `${name} stayed on ${id}`).not.toContain(name);
        }
      }, LONG);
      previous = want;
      seen += 1;
    }
    expect(seen).toBe(BRANCH_IDS.length);
  };

  const expectChangesFollow = async (dock: string) => {
    let previous: string[] = [];
    let seen = 0;
    for (const id of allBranches()) {
      await pick(id);
      const branch = id.split("@")[1];
      const want = changedOf(id).map(baseName);
      await waitFor(() => {
        // Found afresh: a branch switch may remount the sidebar.
        const sidebar = screen.getByRole("complementary", { name: dock });
        expect(
          within(sidebar).queryAllByText(branch).length,
          `${branch} not shown for ${id}`,
        ).toBeGreaterThan(0);
        for (const name of want) {
          expect(
            within(sidebar).queryAllByText(name).length,
            `${name} missing on ${id}`,
          ).toBeGreaterThan(0);
        }
        for (const name of previous.filter((n) => !want.includes(n))) {
          expect(
            within(sidebar).queryAllByText(name).length,
            `${name} stayed on ${id}`,
          ).toBe(0);
        }
      }, LONG);
      previous = want;
      seen += 1;
    }
    expect(seen).toBe(BRANCH_IDS.length);
  };

  it("every branch draws its own files, and a branch switch redraws them", async () => {
    await boot(`${FULL}files`);
    await expectFilesFollow();
  });

  it("every branch shows its own name and changes in Source Control", async () => {
    await boot(`${FULL}source-control`);
    await expectChangesFollow("Workspace");
  });

  describe.each(TOUCH_DRAWER)("in the drawer: %s", (_where, query) => {
    it("every branch draws its own files", async () => {
      await boot(query);
      await expectFilesFollow();
    });

    it("every branch shows its own name and changes", async () => {
      await boot(query);
      press(rail("Source Control", "Sidebar"));
      await expectChangesFollow("Sidebar");
    });
  });
});

describe("the label is live", () => {
  const FORMAT = /^DEMO · P\d · [^·]+ · (Desktop|iPhone|iPad) · [^·]+$/;
  const pathIn = (id: string) =>
    new RegExp(
      pathTo(id)
        .map((n) => escapeRe(n.name))
        .join(".*"),
    );
  const secondLine = () =>
    document.querySelectorAll("[data-demo-label] p")[1]?.textContent ?? "";
  // About one line of the label's small text in a frame some 520 CSS px wide.
  const ONE_LINE = 80;
  const SWITCH = { name: /links to other projects/i };
  const MOBILE = "Hylla mobile";

  it("names the path and panel on load", async () => {
    await boot(`${FULL}baseline`);
    expect(labelWords()).toMatch(pathIn("hylla-mobile@work/drawer"));
    expect(labelWords()).toMatch(/\bTerminals\b/);
  });

  it("follows every branch, keeping the line the capture parses", async () => {
    await boot(`${FULL}baseline`);
    let seen = 0;
    for (const id of allBranches()) {
      await pick(id);
      await waitFor(() => expect(labelWords()).toMatch(pathIn(id)));
      expect(firstLine()).toMatch(FORMAT);
      seen += 1;
    }
    expect(seen).toBe(BRANCH_IDS.length);
  });

  it("follows every panel, and drops the one it left", async () => {
    await boot(`${FULL}baseline`);
    const panels = ["Files", "Source Control", "Applets", "Terminals"];
    for (const panel of panels) {
      press(rail(panel));
      await waitFor(() => {
        const words = labelWords();
        expect(words).toContain(panel);
        for (const other of panels.filter((p) => p !== panel)) {
          expect(words, `still says ${other}`).not.toContain(other);
        }
      });
      expect(firstLine()).toMatch(FORMAT);
    }
  });

  it.each<[string, string, () => unknown]>([
    ["a panel press", "baseline", () => press(rail("Files"))],
    ["a pick", "baseline", () => pick("book@main")],
    ["a pick", "source-control", () => pick("book@main")],
    [
      "the link switch",
      "baseline",
      async () => {
        await screen.findByRole(
          "button",
          { name: `${MOBILE} board settings` },
          LONG,
        );
        await setLinks(MOBILE, true);
      },
    ],
    [
      "the link switch",
      "board-setting",
      async () => press(await screen.findByRole("switch", SWITCH, LONG)),
    ],
    [
      "a pin",
      "before-pin",
      async () => {
        await showApplets();
        press(quizIn(pinButtons(), STANDALONE_APPLET.name));
        await waitFor(() => expect(unpinButtons()).toHaveLength(1));
      },
    ],
    [
      "an unpin",
      "after-pin",
      async () => {
        await showApplets();
        press(quizIn(unpinButtons(), STANDALONE_APPLET.name));
        await waitFor(() => expect(unpinButtons()).toEqual([]));
      },
    ],
  ])("never prints the shot's fixed sentence after %s on %s", async (_act, shot, act) => {
    const query = `${FULL}${shot}`;
    const fixed = readScene(query).shot.says;
    await boot(query);
    await act();
    await waitFor(() => expect(labelWords()).not.toContain(fixed));
    expect(firstLine()).toMatch(FORMAT);
  });

  it("after a reload names what came back, and no shot's sentence", async () => {
    const query = `${FULL}baseline`;
    const fixed = readScene(query).shot.says;
    await boot(query);
    await pick("book@main");
    press(rail("Files"));
    await waitFor(() => expect(demoKept()).toBe(true));

    await boot("");
    const words = labelWords();
    expect(words).toMatch(pathIn("book@main"));
    expect(words).toContain("Files");
    expect(words).not.toContain(fixed);
    expect(firstLine()).toMatch(FORMAT);
  });

  it("keeps its second line to the path and panel, on one line", async () => {
    await boot(`${FULL}baseline`);
    expect(secondLine()).toMatch(pathIn("hylla-mobile@work/drawer"));
    expect(secondLine()).toContain("Terminals");
    expect(secondLine().length).toBeLessThanOrEqual(ONE_LINE);

    press(rail("Source Control"));
    await waitFor(() => expect(secondLine()).toContain("Source Control"));
    expect(secondLine().length).toBeLessThanOrEqual(ONE_LINE);
  });

  describe.each(TOUCH_DRAWER)("in the drawer: %s", (_where, query) => {
    it("follows every branch", async () => {
      await boot(query);
      let seen = 0;
      for (const id of allBranches()) {
        await pick(id);
        await waitFor(() => expect(labelWords()).toMatch(pathIn(id)));
        expect(firstLine()).toMatch(FORMAT);
        seen += 1;
      }
      expect(seen).toBe(BRANCH_IDS.length);
    });

    it("follows the panel, and drops the one it left", async () => {
      await boot(query);
      await waitFor(() => expect(labelWords()).toContain("Files"));
      press(rail("Source Control", "Sidebar"));
      await waitFor(() => {
        const words = labelWords();
        expect(words).toContain("Source Control");
        expect(words).not.toContain("Files");
      });
    });
  });
});
