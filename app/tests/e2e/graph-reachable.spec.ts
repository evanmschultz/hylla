import { expect, type Page, test } from "@playwright/test";

import { collectBrowserErrors } from "./console-collectors";
import { openCommandPalette } from "./palette";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  windowRequests,
} from "./tauri-shell-bridge";

/**
 * Every other graph spec navigates straight to `graph.html`, which proves the
 * page renders and proves nothing about a person being able to FIND it. This
 * one starts on the first screen and never navigates anywhere else.
 */

const FIRST_SCREEN = "/";

const SURFACE = '[data-feature-surface="graph"]';

/** The palette entry under test — the desktop's route to the graph. */
const GRAPH_COMMAND = "Open the graph";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Writes to disk by PATH: a passing test drops body attachments under `list`. */
async function shot(
  page: Page,
  testInfo: import("@playwright/test").TestInfo,
  name: string,
): Promise<void> {
  const file = testInfo.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await testInfo.attach(name, { path: file, contentType: "image/png" });
}

test.describe("the graph is reachable from the app's first screen", () => {
  /**
   * The first screen must SAY what the app is and OFFER the next action without
   * the command palette — a palette entry is a shortcut for someone who already
   * knows the name of the thing they want.
   */
  test("the first screen names Hylla and shows a keyboard-reachable graph button", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    await installTauriShellBridge(page, BACKEND, {});

    // No console-error assertion here, unlike the sibling below: this test owns
    // the graph button, and `keyring-toast.spec.ts` owns a quiet first-screen
    // console. Asserting it twice would put the same failure on two tests.
    await page.goto(FIRST_SCREEN);

    // The identity and the next action, both in the welcome pane. The sidebar's
    // graph panel offers the same action under the same name, deliberately —
    // one action, one name — so the welcome pane is the scope under test.
    const home = page.getByTestId("home-pane");
    await expect(
      home.getByRole("heading", { name: "Hylla", level: 1 }),
    ).toBeVisible();
    await expect(
      home.getByRole("button", { name: "Open the graph" }),
    ).toBeVisible();

    // Rule Zero's progressive disclosure: the detail is CLOSED until asked for.
    const disclosure = page.getByRole("button", {
      name: "What can I do here?",
    });
    await expect(disclosure).toBeVisible();
    await expect(page.getByText("Search it by meaning")).toBeHidden();

    // The persistent route to the graph, visible without opening anything: the
    // sidebar rail goes away with a collapsed sidebar and the palette entry is
    // not an affordance anyone can see. What it OPENS is the sibling below.
    const graphButton = page.getByTestId("open-graph");
    await expect(graphButton).toBeVisible();
    await expect(graphButton).toHaveAccessibleName("Open the graph");
    await graphButton.focus();
    await expect(graphButton).toBeFocused();

    await shot(page, testInfo, `first-screen-${testInfo.project.name}`);

    await expect(page.getByTestId("graph-canvas-root")).toHaveCount(0);
  });

  /**
   * One app: the graph mounts a live canvas inside the window the person is
   * already in, on the app's own background, and no second window is asked for.
   */
  test("command palette opens the graph inside the app with the canvas mounted", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    await installTauriShellBridge(page, BACKEND, GRAPH_ROUTES);
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(FIRST_SCREEN);
    await expect(page.locator("#root")).not.toBeEmpty();
    await shot(page, testInfo, "1-first-screen");

    // No window may be asked for before the user acts, or the run proves
    // nothing about the navigation that follows.
    expect(await windowRequests(page)).toEqual([]);

    // The visible affordance a person actually clicks, not a shortcut they must
    // already know: the header button, or More where the row has no room.
    await openCommandPalette(page);
    const paletteInput = page.getByPlaceholder("Type a command");
    await expect(paletteInput).toBeVisible();

    await paletteInput.fill("graph");
    const entry = page.getByRole("option", {
      name: GRAPH_COMMAND,
      exact: true,
    });
    await expect(entry).toBeVisible();
    await shot(page, testInfo, "2-palette-entry");

    await entry.click();
    await expect(paletteInput).toBeHidden();

    await expectGraphInApp(page, testInfo);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("the welcome pane's graph button opens the graph inside the app", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    await installTauriShellBridge(page, BACKEND, GRAPH_ROUTES);
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(FIRST_SCREEN);
    await page
      .getByTestId("home-pane")
      .getByRole("button", { name: "Open the graph" })
      .click();

    await expectGraphInApp(page, testInfo);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});

/**
 * A live canvas inside the app, on its background, with no window asked for.
 * The budget is generous because the first paint builds a layout from a real
 * corpus read, not a fixture.
 */
async function expectGraphInApp(
  page: Page,
  testInfo: import("@playwright/test").TestInfo,
): Promise<void> {
  const surface = page.locator(SURFACE);
  await expect(surface).toBeVisible();
  await expect(surface).toHaveAccessibleName("Graph");
  await expect(surface.getByTestId("graph-canvas-root")).toBeVisible({
    timeout: 120_000,
  });
  await expect(surface.getByTestId("cosmos-graph")).toBeVisible();
  await expect(surface).toBeFocused();

  const bg = await page.evaluate((sel) => {
    const opaque = (el: Element | null): string => {
      for (let at = el; at; at = at.parentElement) {
        const c = getComputedStyle(at).backgroundColor;
        if (c !== "rgba(0, 0, 0, 0)" && c !== "transparent") return c;
      }
      return "none";
    };
    return {
      surface: opaque(document.querySelector(sel)),
      app: getComputedStyle(document.body).backgroundColor,
    };
  }, SURFACE);
  expect(bg.surface).toBe(bg.app);
  await expect(page.getByRole("main")).toHaveCount(1);

  expect(await windowRequests(page)).toEqual([]);
  await shot(page, testInfo, `graph-in-app-${testInfo.project.name}`);
  await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(
    0,
  );
}
