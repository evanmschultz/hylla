// @vitest-environment jsdom

import { screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  alerts,
  boot,
  chooseTheme,
  endTest,
  FULL,
  firstLine,
  LONG,
  linksOn,
  nameOfPath,
  openCard,
  pick,
  pickerLabel,
  pinButtons,
  press,
  quizIn,
  rail,
  setLinks,
  showApplets,
  stubPage,
  type stubStorage,
  unpinButtons,
} from "./boot.test-support";
import { LINKED_CARD, STANDALONE_APPLET } from "./fixture";

vi.mock("react-dom/client", async (original) =>
  (await import("./boot.test-support")).recordRoots(
    await original<typeof import("react-dom/client")>(),
  ),
);
vi.mock("@tanstack/react-virtual", async () => {
  return (await import("./boot.test-support")).allRows;
});

let store: ReturnType<typeof stubStorage>;
beforeEach(() => {
  store = stubPage();
});
afterEach(endTest);

const START = `${FULL}baseline`;
const HOME = "hylla-mobile@work/drawer";
const HOME_PANEL = "Terminals";
const LINKING = "Drawer picker wording";
const MOBILE = "Hylla mobile";
const OFF_WORDS = /links to other projects[^.]*\boff\b/i;

const demoKeys = () => store.keys().filter((k) => k.startsWith("hylla-demo-"));
const kept = () => waitFor(() => expect(demoKeys().length).toBeGreaterThan(0));

/** The frame comes back at the same page: the URL names nothing to show. */
const reload = () => boot("");

const pressedPanel = () =>
  ["Files", "Source Control", "Terminals", "Applets"].filter(
    (name) => rail(name).getAttribute("aria-pressed") === "true",
  );

async function pinQuiz() {
  await showApplets();
  press(quizIn(pinButtons(), STANDALONE_APPLET.name));
  await waitFor(() => expect(unpinButtons()).toHaveLength(1));
}

const linkOn = async () => {
  await screen.findByRole("button", { name: `${MOBILE} board settings` }, LONG);
  await setLinks(MOBILE, true);
};

const followable = () =>
  screen.queryAllByRole("link", { name: new RegExp(LINKED_CARD.title) });

const expectLightTheme = () =>
  waitFor(() => {
    const root = document.documentElement.classList;
    expect(root.contains("light")).toBe(true);
    expect(root.contains("dark")).toBe(false);
  }, LONG);

/** Everything the demo keeps, away from where a plain page starts. */
async function changeEverything() {
  await boot(START);
  await linkOn();
  await chooseTheme("dark");
  await pick("book@main");
  await pinQuiz();
  press(rail("Files"));
  await kept();
}

/** The plain page, read through each thing a saved value could have touched. */
async function expectPlainPage() {
  expect(firstLine()).toBe("DEMO · P5 · baseline · Desktop · landscape");
  expect(pickerLabel()).toBe(nameOfPath(HOME));
  expect(pressedPanel()).toEqual([HOME_PANEL]);
  expect(await linksOn(MOBILE)).toBe(false);
  await showApplets();
  expect(unpinButtons()).toEqual([]);
  expect(pinButtons().length).toBeGreaterThanOrEqual(2);
  await expectLightTheme();
  expect(alerts()).toEqual([]);
}

describe("what the frame's unloading must not lose", () => {
  it("the selection, and nothing else comes with it", async () => {
    await boot(START);
    await pick("book@main");
    await kept();

    await reload();
    expect(pickerLabel()).toBe(nameOfPath("book@main"));
    expect(pressedPanel()).toEqual([HOME_PANEL]);
    await showApplets();
    expect(unpinButtons()).toEqual([]);
  });

  it("the panel, and nothing else comes with it", async () => {
    await boot(START);
    press(rail("Files"));
    await kept();

    await reload();
    expect(pressedPanel()).toEqual(["Files"]);
    expect(pickerLabel()).toBe(nameOfPath(HOME));
  });

  it("the pins, only on their project", async () => {
    await boot(START);
    await pick("book@main");
    await pinQuiz();
    await kept();

    await reload();
    expect(pickerLabel()).toBe(nameOfPath("book@main"));
    await showApplets();
    expect(unpinButtons()).toHaveLength(1);
    await pick(HOME);
    await showApplets();
    expect(unpinButtons()).toEqual([]);
  });

  it("the link setting, and only that", async () => {
    await boot(START);
    await linkOn();
    await kept();

    await reload();
    expect(pickerLabel()).toBe(nameOfPath(HOME));
    expect(pressedPanel()).toEqual([HOME_PANEL]);
    await openCard(LINKING);
    await waitFor(() => expect(followable().length).toBeGreaterThan(0), LONG);
  });
});

/**
 * Touch frames always carry a query, and a query wins, so nothing here restores
 * on a phone or an iPad: reopening one is the shot's own start.
 */
describe("a query against what was saved", () => {
  async function saveAwayFromHome() {
    await boot(START);
    await pick("book@main");
    press(rail("Files"));
    await kept();
  }

  it("no query restores it", async () => {
    await saveAwayFromHome();
    await boot("");
    expect(pickerLabel()).toBe(nameOfPath("book@main"));
    expect(pressedPanel()).toEqual(["Files"]);
  });

  it("a query naming the whole scene wins", async () => {
    await saveAwayFromHome();
    await boot(START);
    expect(pickerLabel()).toBe(nameOfPath(HOME));
    expect(pressedPanel()).toEqual([HOME_PANEL]);
  });

  it.each([
    ["?shot=baseline", "DEMO · P5 · baseline · Desktop · landscape"],
    ["?orient=landscape", "DEMO · P5 · baseline · Desktop · landscape"],
    ["?device=desktop", "DEMO · P5 · baseline · Desktop · landscape"],
  ])("a query naming only part of it wins: %s", async (query, line) => {
    await saveAwayFromHome();
    await boot(query);
    expect(firstLine()).toBe(line);
    expect(pickerLabel()).toBe(nameOfPath(HOME));
    expect(pressedPanel()).toEqual([HOME_PANEL]);
  });

  it.each([
    ["?device=iphone", "DEMO · P1 · picker-open · iPhone · portrait"],
    ["?device=ipad", "DEMO · P1 · picker-open · iPad · portrait"],
    [
      "?device=ipad&orient=compact",
      "DEMO · P1 · picker-open · iPad · compact width (Split View)",
    ],
  ])("a touch frame's query wins: %s", async (query, line) => {
    await saveAwayFromHome();
    await boot(query);
    expect(firstLine()).toBe(line);
    expect(pickerLabel()).toBe(nameOfPath(HOME));
  });

  it("a touch frame opened again goes back to its shot, whatever it did", async () => {
    const query = "?device=iphone&orient=portrait&shot=picker-closed";
    await boot(query);
    await pick("book@main");

    await boot(query);
    expect(pickerLabel()).toBe(nameOfPath(HOME));
  });
});

describe("where it is kept", () => {
  it("only under the demo's prefix: without those keys, nothing returns", async () => {
    await changeEverything();
    for (const key of demoKeys()) store.removeItem(key);

    await reload();
    await expectPlainPage();
  });

  it.each([
    "not json",
    "null",
    "[]",
    "7",
    '"gone@main"',
    '{"selection":"gone@main","panel":"gone","pins":7,"links":"maybe"}',
    '{"pins":{"hylla-mobile":7,"book":"gone"},"links":{"hylla-mobile":"maybe"}}',
  ])("a stale value %s never throws, and the page starts plain", async (stale) => {
    await changeEverything();
    for (const key of demoKeys()) store.setItem(key, stale);

    await reload();
    await expectPlainPage();
  });
});

describe("Reset demo", () => {
  const reset = () => {
    const [control] = screen.getAllByRole("button", { name: /reset demo/i });
    press(control);
  };

  // Nothing reloads here: no boot can tidy up after a Reset that only cleared
  // storage and left the running page as it was.
  it("changes the running page when pressed, the theme too", async () => {
    await changeEverything();
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(store.getItem("hylla-ui-theme-shadow")).toBe("dark");

    reset();

    await waitFor(() => {
      expect(pickerLabel()).toBe(nameOfPath(HOME));
      expect(pressedPanel()).toEqual([HOME_PANEL]);
    }, LONG);
    await expectLightTheme();
    expect(store.getItem("hylla-ui-theme-shadow")).not.toBe("dark");
    expect(await linksOn(MOBILE)).toBe(false);
    await pick("book@main");
    await showApplets();
    expect(unpinButtons()).toEqual([]);
    expect(alerts()).toEqual([]);
  });

  it("writes nothing old back on the next act", async () => {
    await changeEverything();
    reset();
    await waitFor(() => expect(pickerLabel()).toBe(nameOfPath(HOME)), LONG);

    press(rail("Source Control"));
    await kept();
    await reload();

    expect(pickerLabel()).toBe(nameOfPath(HOME));
    expect(pressedPanel()).toEqual(["Source Control"]);
    await expectLightTheme();
    expect(await linksOn(MOBILE)).toBe(false);
    await pick("book@main");
    await showApplets();
    expect(unpinButtons()).toEqual([]);
  });

  it("clears what the demo kept, the product's keys too, and no one else's", async () => {
    store.setItem("not-the-demo", "keep");
    await changeEverything();
    store.setItem("hylla-ui-mini-window-geom", '{"x":1,"y":2}');

    reset();
    await waitFor(() => expect(pickerLabel()).toBe(nameOfPath(HOME)), LONG);
    await reload();

    expect(pickerLabel()).toBe(nameOfPath(HOME));
    expect(pressedPanel()).toEqual([HOME_PANEL]);
    await expectLightTheme();
    await pick("book@main");
    await showApplets();
    expect(unpinButtons()).toEqual([]);
    expect(pinButtons().length).toBeGreaterThanOrEqual(2);

    expect(store.getItem("not-the-demo")).toBe("keep");
    expect(store.getItem("hylla-ui-mini-window-geom")).toBeNull();
  });

  it("turns the link setting back off", async () => {
    await boot(START);
    await linkOn();
    await kept();
    reset();
    await waitFor(async () => expect(await linksOn(MOBILE)).toBe(false), LONG);
    await reload();
    const card = await openCard(LINKING);
    expect(card.textContent).toMatch(OFF_WORDS);
    expect(followable()).toEqual([]);
  });
});
