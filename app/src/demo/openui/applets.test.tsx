// @vitest-environment jsdom

import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  acts,
  allProjects,
  appletsPanel,
  boot,
  endTest,
  expectNoticeFrom,
  FULL,
  LONG,
  nameOf,
  PROJECT_IDS,
  pick,
  pinButtons,
  press,
  pressKey,
  quizIn,
  showApplets,
  stubPage,
  unpinButtons,
} from "./boot.test-support";
import { STANDALONE_APPLET } from "./fixture";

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

const QUIZ = STANDALONE_APPLET.name;
const NOTHING = /nothing pinned/i;
const INTENT = { name: "Look and feel through OpenUI" };

const firstBranchOf = (id: string) => {
  const project = allProjects().find((p) => p.id === id);
  const branch = project?.children.find((c) => c.kind === "branch");
  if (!branch) throw new Error(`no branch in ${id}`);
  return branch.id;
};

const openApplet = () => {
  const [control] = screen.getAllByRole("button", {
    name: /standalone applet|learning quiz/i,
  });
  press(control);
};
const openIntent = () => {
  const [control] = screen.getAllByRole("button", { name: /openui/i });
  press(control);
};
const appletShown = () =>
  screen.findByRole("region", { name: `${QUIZ}, standalone applet` }, LONG);

const pinQuiz = async () => {
  press(quizIn(pinButtons(), QUIZ));
  await waitFor(() => expect(unpinButtons()).toHaveLength(1));
};

/** What is reached with no URL at all. */
describe("the applet and the intent, from a control", () => {
  it("the standalone applet opens", async () => {
    await boot(`${FULL}baseline`);
    openApplet();
    await appletShown();
  });

  it("the intent panel opens", async () => {
    await boot(`${FULL}baseline`);
    openIntent();
    await screen.findByRole("heading", INTENT, LONG);
  });

  it("a control brings the board back from the intent", async () => {
    await boot(`${FULL}baseline`);
    openIntent();
    await screen.findByRole("heading", INTENT, LONG);
    const [toBoard] = screen.queryAllByRole("button", { name: /\bboard\b/i });
    if (toBoard) press(toBoard);
    else openIntent();
    await screen.findByRole(
      "button",
      { name: /^Open Drawer picker wording/ },
      LONG,
    );
  });
});

describe("the pin picker", () => {
  it("lists every demo applet, and pins none by itself", async () => {
    await boot(`${FULL}baseline`);
    await showApplets();
    const names = pinButtons().map(nameOf);
    expect(names.length).toBeGreaterThanOrEqual(2);
    expect(new Set(names).size).toBe(names.length);
    expect(names.some((n) => n.includes(QUIZ))).toBe(true);
    expect(unpinButtons()).toEqual([]);
    expect(appletsPanel().textContent).toMatch(NOTHING);
  });

  it("pins and unpins by click", async () => {
    await boot(`${FULL}baseline`);
    await showApplets();
    await pinQuiz();
    expect(appletsPanel().textContent).not.toMatch(NOTHING);
    press(quizIn(unpinButtons(), QUIZ));
    await waitFor(() => expect(unpinButtons()).toEqual([]));
    expect(appletsPanel().textContent).toMatch(NOTHING);
  });

  it.each([
    ["Enter", "Enter"],
    ["Space", " "],
  ] as const)("pins and unpins by %s", async (_name, key) => {
    await boot(`${FULL}baseline`);
    await showApplets();
    pressKey(quizIn(pinButtons(), QUIZ), key);
    await waitFor(() => expect(unpinButtons()).toHaveLength(1));
    pressKey(quizIn(unpinButtons(), QUIZ), key);
    await waitFor(() => expect(unpinButtons()).toEqual([]));
  });

  it("a pin stays with its project, on every project", async () => {
    await boot(`${FULL}baseline`);
    await showApplets();
    const size = pinButtons().length;
    let seen = 0;
    for (const id of PROJECT_IDS) {
      await pick(firstBranchOf(id));
      await showApplets();
      expect(unpinButtons(), `${id} began with a pin`).toEqual([]);
      expect(pinButtons(), id).toHaveLength(size);
      await pinQuiz();
      seen += 1;
    }
    expect(seen).toBe(4);
    await pick(firstBranchOf("hylla"));
    await showApplets();
    expect(unpinButtons()).toHaveLength(1);
  });

  it("a project's branches share its pins", async () => {
    await boot(`${FULL}baseline`);
    await pick("hylla-mobile@main");
    await showApplets();
    await pinQuiz();
    await pick("hylla-mobile@work/drawer");
    await showApplets();
    expect(unpinButtons()).toHaveLength(1);
  });

  it("opening an applet adds no pin", async () => {
    await boot(`${FULL}baseline`);
    openApplet();
    await appletShown();
    await showApplets();
    expect(unpinButtons()).toEqual([]);
    expect(appletsPanel().textContent).toMatch(NOTHING);
  });
});

describe("the standalone applet's own pin", () => {
  it("pins to the selected project", async () => {
    await boot(`${FULL}before-pin`);
    const applet = await appletShown();
    press(within(applet).getByRole("button", { name: /pin to this project/i }));
    await screen.findByText(/Pinned to Children’s book/, {}, LONG);
    await showApplets();
    expect(unpinButtons()).toHaveLength(1);
  });
});

describe("a pinned row", () => {
  it("opens its applet or says it is not in this demo", async () => {
    await boot(`${FULL}baseline`);
    await showApplets();
    await pinQuiz();
    const row = within(appletsPanel())
      .getAllByRole("button", { name: new RegExp(QUIZ) })
      .find((b) => !/^(un)?pin\b/i.test(nameOf(b)));
    if (!row) throw new Error("the pinned applet has no row");
    expect(await acts(row)).toBe(true);
  });
});

describe("a control the demo has no route for", () => {
  it("the picker's Open a project says so", async () => {
    await boot(`${FULL}baseline`);
    press(screen.getByTestId("project-picker"));
    await expectNoticeFrom(
      await screen.findByRole("button", { name: "Open a project" }, LONG),
    );
  });
});
