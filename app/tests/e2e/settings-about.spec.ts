import type { Page } from "@playwright/test";
import type { Result } from "axe-core";
import { AxeBuilder } from "./a11y-scan";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";
import { installSettingsIpc, SETTINGS_WINDOW } from "./tauri-ipc-mock";

/**
 * About & licences, rendered. Layout and keyboard focus are properties jsdom
 * cannot see, so they are checked here in a real browser.
 *
 * SHELL MOCK: the settings window is a Tauri webview. Nothing on this page
 * reads the corpus, so the mock answers the app, os and CLI-status calls with
 * fixed values and proves nothing about a backend. The CLI
 * install itself is proven against the real binary in
 * `src-tauri/tests/it/cli_command.rs` and `src-tauri/src/cli_install.rs`.
 */

const ABOUT_URL = "/settings.html?tab=about";

type AppInfo = { name: string; version: string; identifier: string };

async function installSettingsShell(
  page: Page,
  cli: Record<string, unknown> = {},
  app: Partial<AppInfo> = {},
): Promise<void> {
  const appInfo: AppInfo = {
    name: "Hylla",
    version: "0.0.1",
    identifier: "app.hylla",
    ...app,
  };
  await installSettingsIpc(page, {
    os: {
      platform: "macos",
      arch: "aarch64",
      family: "unix",
      os_type: "macos",
      version: "26.0",
      eol: "\n",
      exe_extension: "",
    },
    answers: {
      ...SETTINGS_WINDOW,
      "plugin:app|name": { value: appInfo.name },
      "plugin:app|version": { value: appInfo.version },
      "plugin:app|identifier": { value: appInfo.identifier },
      hylla_cli_status:
        typeof cli.error === "string"
          ? { reject: cli.error }
          : {
              value: {
                state: "missing",
                link: "~/.local/bin/hylla",
                linkDir: "~/.local/bin",
                pointsAt: null,
                pathChecked: true,
                onPath: true,
                shadowedBy: null,
                profile: "~/.zprofile",
                pathLine: 'export PATH="$HOME/.local/bin:$PATH"',
                ...cli,
              },
            },
      "plugin:store|entries": { value: [] },
      "plugin:store|keys": { value: [] },
      "plugin:store|values": { value: [] },
      "plugin:store|get": { value: [null, false] },
      "plugin:store|length": { value: 0 },
      "plugin:store|has": { value: false },
    },
  });
}

async function openAbout(page: Page): Promise<void> {
  await installSettingsShell(page);
  await page.goto(ABOUT_URL);
  await expect(page.getByTestId("about-cli-status")).toHaveText(
    "Not installed.",
    { timeout: 30_000 },
  );
}

test("a long licence never hides the package it belongs to", async ({
  page,
}) => {
  await openAbout(page);
  // aws-lc-sys declares the longest licence expression in the shipped graph.
  await page.getByLabel("Find a package or licence").fill("aws-lc-sys");
  const rust = page.getByTestId("about-licences-rust");
  await expect(rust).toContainText("(1 of");
  const row = rust.locator("li").first();
  await row.scrollIntoViewIfNeeded();
  const geometry = await row.evaluate((li) => {
    const name = li.firstElementChild as HTMLElement;
    const list = li.parentElement as HTMLElement;
    return {
      nameShown: name.clientWidth,
      nameNeeds: name.scrollWidth,
      listShown: list.clientWidth,
      listNeeds: list.scrollWidth,
    };
  });
  // The name must be readable, not clipped to nothing.
  expect(geometry.nameShown, JSON.stringify(geometry)).toBeGreaterThanOrEqual(
    geometry.nameNeeds,
  );
  // And the licence must wrap inside the list, not run off its edge.
  expect(geometry.listNeeds, JSON.stringify(geometry)).toBeLessThanOrEqual(
    geometry.listShown,
  );
});

test("a long path the command is taken by stays inside the page", async ({
  page,
}) => {
  // A folder name with no spaces gives the browser no place to break the line.
  const pointsAt = `~/Applications/${"AVeryLongFolderNameWithNoSpaces".repeat(6)}/Tool.app/Contents/MacOS/tool`;
  await installSettingsShell(page, { state: "foreign", pointsAt });
  await page.goto(ABOUT_URL);
  const status = page.getByTestId("about-cli-status");
  await expect(status).toContainText("taken by another program", {
    timeout: 30_000,
  });
  const geometry = await status.evaluate((p) => {
    const main = p.closest("main") as HTMLElement;
    return {
      statusShown: p.clientWidth,
      statusNeeds: p.scrollWidth,
      mainShown: main.clientWidth,
      mainNeeds: main.scrollWidth,
    };
  });
  expect(geometry.statusNeeds, JSON.stringify(geometry)).toBeLessThanOrEqual(
    geometry.statusShown,
  );
  expect(geometry.mainNeeds, JSON.stringify(geometry)).toBeLessThanOrEqual(
    geometry.mainShown,
  );
});

/**
 * Every box inside `scope` that runs past `scope`'s right edge, and every box
 * whose own content is wider than it: either way part of a value is cut off
 * or has to be scrolled to, whether or not some ancestor hides the overflow.
 */
async function overflowing(
  page: Page,
  scope: string,
): Promise<{ text: string; right: number; edge: number }[]> {
  return page.locator(scope).evaluate((root) => {
    const edge = root.getBoundingClientRect().right + 1;
    const out: { text: string; right: number; edge: number }[] = [];
    const text = (el: Element) => (el.textContent ?? "").slice(0, 60);
    for (const el of root.querySelectorAll("*")) {
      for (const r of el.getClientRects()) {
        if (r.width > 0 && r.right > edge) {
          out.push({
            text: text(el),
            right: Math.round(r.right),
            edge: Math.round(edge),
          });
        }
      }
      // A screen-reader-only label is clipped on purpose; nothing is lost.
      const cs = getComputedStyle(el);
      const hidden = cs.clipPath !== "none" || cs.clip !== "auto";
      if (
        !hidden &&
        el.clientWidth > 0 &&
        el.scrollWidth > el.clientWidth + 1
      ) {
        out.push({
          text: text(el),
          right: el.scrollWidth,
          edge: el.clientWidth,
        });
      }
    }
    return out;
  });
}

// No spaces anywhere, so the browser has no ordinary place to break.
const LONG = "AVeryLongFolderNameWithNoSpaces".repeat(5);

const LONG_CLI_STATES: [string, Record<string, unknown>][] = [
  [
    "installed, not on PATH",
    {
      state: "installed",
      onPath: false,
      link: `~/${LONG}/hylla`,
      profile: `~/${LONG}/.zprofile`,
      pathLine: `export PATH="$HOME/${LONG}:$PATH"`,
    },
  ],
  [
    "installed, PATH not checked",
    { state: "installed", pathChecked: false, linkDir: `~/${LONG}/bin` },
  ],
  [
    "installed, shadowed",
    { state: "installed", shadowedBy: `~/${LONG}/bin/hylla` },
  ],
  [
    "another Hylla",
    {
      state: "other_hylla",
      link: `~/${LONG}/hylla`,
      pointsAt: `/Applications/${LONG}.app/Contents/MacOS/Hylla`,
    },
  ],
  [
    "another program",
    {
      state: "foreign",
      link: `~/${LONG}/hylla`,
      pointsAt: `~/Applications/${LONG}/Tool.app/Contents/MacOS/tool`,
    },
  ],
];

for (const [label, cli] of LONG_CLI_STATES) {
  test(`every long value wraps inside the page: ${label}`, async ({ page }) => {
    await installSettingsShell(page, cli, {
      name: `Hylla${LONG}`,
      version: `0.0.1-${LONG}`,
      identifier: `app.hylla.test.${LONG}`,
    });
    await page.goto(ABOUT_URL);
    // The status has loaded once a button other than "Checking…" shows.
    await expect(
      page.getByRole("button", {
        name: /^(Install hylla command|Check again)$/,
      }),
    ).toBeVisible({ timeout: 30_000 });
    await expect(page.getByText(`app.hylla.test.${LONG}`)).toBeVisible();
    const sideways = await page
      .locator("main")
      .evaluate((m) => ({ shown: m.clientWidth, needs: m.scrollWidth }));
    expect(sideways.needs, JSON.stringify(sideways)).toBeLessThanOrEqual(
      sideways.shown,
    );
    expect(await overflowing(page, "main")).toEqual([]);
  });
}

test("a long error from the command check wraps inside the page", async ({
  page,
}) => {
  // The backend's errors name paths, and a path can have nowhere to break.
  await installSettingsShell(page, {
    error: `reading ~/${LONG}/hylla: permission denied`,
  });
  await page.goto(ABOUT_URL);
  await expect(page.locator('[data-tone="error"]')).toContainText(
    "permission denied",
    { timeout: 30_000 },
  );
  expect(await overflowing(page, "main")).toEqual([]);
});

/** Adds `LONG` to every alert's title and message inside `scope`. */
async function lengthenAlerts(page: Page, scope: string): Promise<number> {
  return page.locator(scope).evaluate((root, long) => {
    const parts = root.querySelectorAll(
      '[role="alert"] [data-slot="alert-title"], [role="alert"] [data-slot="alert-description"]',
    );
    for (const el of parts) el.append(` ${long}`);
    return root.querySelectorAll('[role="alert"]').length;
  }, LONG);
}

test("every alert on the page wraps a long message", async ({
  page,
  browserErrors,
}) => {
  browserErrors.expect(
    /^Failed to load resource: the server responded with a status of 500 \(Internal Server Error\)$/,
  );
  // An error message is whatever the failure says, so each alert must hold
  // any length. Every error the page can show is raised at once here.
  await installSettingsShell(page, { error: "permission denied" });
  await page.route(
    (url) => url.pathname.endsWith("/settings/licences.json"),
    (route) => route.fulfill({ status: 500 }),
  );
  await page.route("**/licence-texts.json*", (route) =>
    route.request().resourceType() === "fetch"
      ? route.fulfill({ status: 500 })
      : route.continue(),
  );
  await page.goto(ABOUT_URL);
  await expect(page.locator('main [data-tone="error"]')).toHaveCount(2, {
    timeout: 30_000,
  });
  expect(await lengthenAlerts(page, "main")).toBe(2);
  expect(await overflowing(page, "main")).toEqual([]);

  await page
    .getByRole("button", { name: "Apache 2.0: Hylla's licence and notice" })
    .click();
  await expect(
    page.getByRole("dialog").locator('[data-tone="error"]'),
  ).toContainText("did not load");
  expect(await lengthenAlerts(page, '[role="dialog"]')).toBe(1);
  expect(await overflowing(page, '[role="dialog"]')).toEqual([]);
});

test("a licence dialog wraps a long file path and its texts", async ({
  page,
}) => {
  await openAbout(page);
  // No one package has both a deep path and a standard text, so two rows.
  // libdbus-sys ships a notice four folders deep. rquickjs-sys gets a standard
  // text, with the line naming its holder, beside its own nested file.
  const rows = [
    {
      name: "libdbus-sys",
      file: "vendor/dbus/cmake/modules/COPYING-CMAKE-SCRIPTS",
      holder: false,
    },
    { name: "rquickjs-sys", file: "quickjs/LICENSE", holder: true },
  ];
  for (const row of rows) {
    await page.getByLabel("Find a package or licence").fill(row.name);
    await page
      .getByRole("button", { name: new RegExp(`licence text of ${row.name} `) })
      .first()
      .click();
    const text = page.getByTestId("licence-text");
    await expect(
      text.getByRole("heading", { level: 3, name: row.file, exact: true }),
    ).toBeVisible();
    if (row.holder) {
      await expect(page.getByTestId("standard-holder")).toBeVisible();
    }
    expect(await overflowing(page, '[role="dialog"]')).toEqual([]);
    const box = await page.getByRole("dialog").boundingBox();
    const width = page.viewportSize()?.width ?? 0;
    expect(box && box.x + box.width).toBeLessThanOrEqual(width);
    await page.keyboard.press("Escape");
    await expect(text).toHaveCount(0);
  }
});

test("a licence dialog wraps a file name with nowhere to break", async ({
  page,
}) => {
  // Real names break at their hyphens and slashes; this one cannot, so it
  // proves the dialog itself wraps rather than relying on the data.
  await page.route("**/licence-texts.json*", async (route) => {
    // Only the texts themselves; the `?url` module that names them passes.
    if (route.request().resourceType() !== "fetch") return route.continue();
    // On a connection of its own, closed after: Vite drops a socket idle for
    // five seconds, and Playwright's fetch pool would keep this one for the
    // whole worker (ECONNRESET on a later fetch).
    const response = await route.fetch({
      headers: { ...route.request().headers(), connection: "close" },
    });
    const body = (await response.json()) as {
      hylla: { file: string; id: string }[];
    };
    body.hylla[0].file = `LICENSE-${LONG}`;
    await route.fulfill({ response, json: body });
  });
  await openAbout(page);
  await page
    .getByRole("button", { name: "Apache 2.0: Hylla's licence and notice" })
    .click();
  await expect(page.getByTestId("licence-text")).toContainText(LONG);
  expect(await overflowing(page, '[role="dialog"]')).toEqual([]);
});

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

function summary(violations: Result[]): string[] {
  return violations.map(
    (v) =>
      `${v.id}: ${v.nodes.length} node(s) e.g. ${v.nodes[0]?.target.join(" ")}`,
  );
}

// The whole window, not only <main>: the tab strip and the dialog layer are
// where a scoped scan went blind.
for (const scheme of ["dark", "light"] as const) {
  test(`the whole settings window passes axe in ${scheme} mode`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openAbout(page);
    await expect(page.getByTestId("about-licences-rust")).toBeVisible();
    const { violations } = await new AxeBuilder({ page })
      .withTags(WCAG_TAGS)
      .analyze();
    expect(summary(violations)).toEqual([]);
  });
}

test("the selected tab controls a panel that exists", async ({ page }) => {
  await openAbout(page);
  const tab = page.getByRole("tab", { selected: true });
  await expect(tab).toHaveText("About & licences");
  const panelId = await tab.getAttribute("aria-controls");
  expect(panelId).toBeTruthy();
  const panel = page.locator(`[id="${panelId}"]`);
  await expect(panel).toHaveAttribute("role", "tabpanel");
  await expect(panel.getByTestId("about-cli")).toBeVisible();
});

test("a licence opens its full text and closing gives focus back", async ({
  page,
}) => {
  await openAbout(page);
  await page.getByLabel("Find a package or licence").fill("serde_json");
  const button = page.getByRole("button", {
    name: /licence text of serde_json /,
  });
  await button.first().click();
  const text = page.getByTestId("licence-text");
  await expect(text).toContainText("Permission is hereby granted");
  const { violations } = await new AxeBuilder({ page })
    .withTags(WCAG_TAGS)
    .analyze();
  expect(summary(violations)).toEqual([]);
  await page.keyboard.press("Escape");
  await expect(text).toHaveCount(0);
  await expect(button.first()).toBeFocused();
});

test("the NCSA text says its blank is the licence as published", async ({
  page,
}) => {
  // libfuzzer-sys ships no NCSA file, so the standard text is shown, and its
  // clause 3 keeps SPDX's unfilled licensor name.
  await openAbout(page);
  await page.getByLabel("Find a package or licence").fill("libfuzzer-sys");
  await page
    .getByRole("button", { name: /licence text of libfuzzer-sys / })
    .first()
    .click();
  const note = page.getByTestId("kept-blank");
  await expect(note).toHaveText(
    "This licence, as published, leaves a blank: <Name of Development Group, Name of Institution>. We show it unchanged.",
  );
  await note.scrollIntoViewIfNeeded();
  await expect(note).toBeVisible();
  // The innermost section: the one text the note sits beside.
  await expect(
    page
      .locator("section", { has: note })
      .last()
      .getByRole("heading", { level: 3 }),
  ).toHaveText("Standard NCSA text");
  await expect(page.getByTestId("kept-blank")).toHaveCount(1);
  const { violations } = await new AxeBuilder({ page })
    .withTags(WCAG_TAGS)
    .analyze();
  expect(summary(violations)).toEqual([]);
});

test("Tab reaches the install button and shows where focus is", async ({
  page,
}) => {
  await openAbout(page);
  const install = page.getByRole("button", { name: "Install hylla command" });
  await expect(install).toBeVisible();
  // Real key presses from the top of the page: the tab strip, the header
  // buttons, then the command card.
  await page.locator("body").click({ position: { x: 1, y: 1 } });
  let reached = false;
  for (let i = 0; i < 40 && !reached; i++) {
    await pressTab(page);
    reached = await install.evaluate((el) => el === document.activeElement);
  }
  expect(reached, "Tab never reached the install button").toBe(true);
  const ring = await install.evaluate((el) => ({
    visible: el.matches(":focus-visible"),
    shadow: getComputedStyle(el).boxShadow,
  }));
  expect(ring.visible).toBe(true);
  expect(ring.shadow, "no focus ring is drawn").not.toBe("none");
});
