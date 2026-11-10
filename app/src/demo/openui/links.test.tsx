// @vitest-environment jsdom

import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  alerts,
  boot,
  endTest,
  FULL,
  LONG,
  linksOn,
  nameOf,
  nameOfPath,
  openCard,
  pick,
  pickerLabel,
  press,
  quiet,
  setLinks,
  stubPage,
} from "./boot.test-support";
import { LINKED_CARD, projectOf } from "./fixture";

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

const HOME = "hylla-mobile@work/drawer";
const LINKING = "Drawer picker wording";
const MOBILE = "Hylla mobile";
const LINK = new RegExp(LINKED_CARD.title);
const OFF_WORDS = /links to other projects[^.]*\boff\b/i;
const ROW = "Links in this card";

// Found afresh: a re-read may redraw the open card.
const linkingCard = () => screen.getByRole("region", { name: LINKING });
const links = () =>
  within(linkingCard()).queryAllByRole("link", { name: LINK });

/** The link in the card's words, away from the Links row under them. */
const bodyLink = () => links().find((a) => !a.closest(`[aria-label="${ROW}"]`));
/** The link in the card's Links row. */
const rowLink = () => links().find((a) => a.closest(`[aria-label="${ROW}"]`));

/**
 * Whatever a person could take to the other card, by any role or none. Short
 * names only: a scrolling region takes focus too, and holds the card's words.
 */
const anythingToFollow = () =>
  [
    ...linkingCard().querySelectorAll(
      'a[href],button,[role="link"],[role="button"],[role="menuitem"],[tabindex]:not([tabindex="-1"])',
    ),
  ].filter((el) => nameOf(el).length <= 80 && LINK.test(nameOf(el)));

const settingsShown = () =>
  screen.findByRole("button", { name: `${MOBILE} board settings` }, LONG);

async function expectFollowedToHylla() {
  // The card itself: the stub that names it on the mobile board has a longer
  // title, so this exact name fails if the mobile board opened that instead.
  await screen.findByRole("region", { name: LINKED_CARD.title }, LONG);
  await waitFor(() =>
    expect(pickerLabel()).toMatch(/^Project: Hylla, (main|work\/navigation)$/),
  );
  await screen.findByRole("button", { name: "Hylla board settings" }, LONG);
  expect(screen.queryByRole("region", { name: LINKING })).toBeNull();
  expect(
    screen.queryByRole("button", { name: `${MOBILE} board settings` }),
  ).toBeNull();
  expect(alerts()).toEqual([]);
}

describe("the link setting, off", () => {
  it("keeps the words, with nothing to follow by any role, and says why", async () => {
    await boot(`${FULL}baseline`);
    await openCard(LINKING);
    expect(within(linkingCard()).getAllByText(LINK).length).toBeGreaterThan(0);
    expect(anythingToFollow()).toEqual([]);
    expect(linkingCard().textContent).toMatch(OFF_WORDS);
  });

  it("goes nowhere when the words themselves are pressed", async () => {
    await boot(`${FULL}baseline`);
    await openCard(LINKING);
    for (const words of within(linkingCard()).getAllByText(LINK)) press(words);
    await quiet();
    expect(pickerLabel()).toBe(nameOfPath(HOME));
    expect(
      screen.queryByRole("region", { name: LINKED_CARD.title }),
    ).toBeNull();
    expect(linkingCard()).toBeTruthy();
  });

  it("does not claim a link was made", async () => {
    await boot(`${FULL}baseline`);
    press(await settingsShown());
    await screen.findByRole(
      "switch",
      { name: /links to other projects/i },
      LONG,
    );
    expect(document.body.textContent).not.toMatch(/Links made: 1/);
  });
});

describe("the setting's own state", () => {
  it("says on screen that its default is not ruled", async () => {
    await boot(`${FULL}baseline`);
    press(await settingsShown());
    const flip = await screen.findByRole(
      "switch",
      { name: /links to other projects/i },
      LONG,
    );
    const words = flip.closest("[data-radix-popper-content-wrapper]");
    expect(words?.textContent).toMatch(/default[^.]*\bnot ruled\b/i);
  });

  it("starts on in the board-setting shot, off on the baseline", async () => {
    await boot(`${FULL}board-setting`);
    const flip = await screen.findByRole(
      "switch",
      { name: /links to other projects/i },
      LONG,
    );
    expect(flip.getAttribute("aria-checked")).toBe("true");

    await boot(`${FULL}baseline`);
    expect(await linksOn(MOBILE)).toBe(false);
  });

  it("belongs to its project: another stays off, and it stays on", async () => {
    await boot(`${FULL}baseline`);
    await settingsShown();
    await setLinks(MOBILE, true);

    await pick("book@main");
    expect(await linksOn(projectOf("book@main").name)).toBe(false);

    await pick(HOME);
    expect(await linksOn(MOBILE)).toBe(true);
  });
});

describe("the link setting, on", () => {
  const WAYS = [
    ["the link in the card's words", bodyLink],
    ["the link in the Links row", rowLink],
  ] as const;

  const followed = async (find: () => HTMLElement | undefined) => {
    await openCard(LINKING);
    await waitFor(() => expect(find()).toBeDefined(), LONG);
    expect(linkingCard().textContent).not.toMatch(OFF_WORDS);
    const link = find();
    if (!link) throw new Error("the link went away");
    press(link);
    await expectFollowedToHylla();
  };

  it.each(WAYS)("%s lands on Hylla's own card", async (_way, find) => {
    await boot(`${FULL}baseline`);
    await settingsShown();
    await setLinks(MOBILE, true);
    await followed(find);
  });

  it.each(
    WAYS,
  )("%s lands there in the cross-link shot, with no setting touched", async (_way, find) => {
    await boot(`${FULL}cross-link`);
    await followed(find);
  });
});

describe("flipping the setting with the card open", () => {
  it("adds the link and takes it away, each without a reload", async () => {
    await boot(`${FULL}baseline`);
    await openCard(LINKING);
    expect(anythingToFollow()).toEqual([]);

    await setLinks(MOBILE, true);
    await waitFor(() => {
      expect(bodyLink()).toBeDefined();
      expect(rowLink()).toBeDefined();
    }, LONG);

    await setLinks(MOBILE, false);
    await waitFor(() => expect(anythingToFollow()).toEqual([]), LONG);
    expect(linkingCard().textContent).toMatch(OFF_WORDS);
  });
});

describe("Hylla's own board", () => {
  it("shows the linked card when simply selected", async () => {
    await boot(`${FULL}baseline`);
    await pick("hylla@main");
    await screen.findByRole(
      "button",
      { name: new RegExp(`^Open ${LINKED_CARD.title}`) },
      LONG,
    );
  });
});
