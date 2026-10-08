import { type ChildProcess, spawn } from "node:child_process";
import { createServer } from "node:net";
import path from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { answerCommands, BACKEND, SETTINGS_ROUTES, settled } from "./a11y-ipc";
import {
  colourAlpha,
  hasVisibleIndicator,
  hideBehindOpaqueModal,
  judgePage,
  judgeSideways,
  selectionMark,
  tabStops,
} from "./a11y-scan";
import { installTauriShellBridge } from "./tauri-shell-bridge";
import { installTauriStub } from "./tauri-stub";

/**
 * Automated accessibility floor (RULE ZERO §2) for the PHONE's own screens:
 * pairing, the lock, a lost link, and a pairing the phone cannot read.
 *
 * SERVED AS THE PHONE BUILD. The spec starts its own Vite in `--mode mobile`,
 * the mode the iOS app is built in, so the phone's IPC redirect and phone-only
 * wording are what is judged — the desktop dev server would serve the same
 * page with the desktop's module graph.
 *
 * THE CLAIM, per screen: zero WCAG 2.0–2.1 A/AA violations and zero WCAG 2.2
 * target-size violations over the whole document, at two phone widths, in
 * light and dark. The phone's native commands answer from fixtures shaped like
 * `mobile/src-tauri`'s replies; this judges how the screens RENDER those
 * answers, never how the native link behaves.
 *
 * The paired phone's settings sheet is judged here too, every tab it shows,
 * at both widths and in both modes: its markup is the phone's own.
 *
 * NOT COVERED HERE: the rest of the paired phone once its link is live. That
 * is the desktop's own App carried over the link, and its markup is the main
 * window's, which `a11y.spec.ts` scans.
 */

/** Phone widths: the smallest current iPhone and the largest. */
const PHONES = [
  { name: "375x667", width: 375, height: 667 },
  { name: "430x932", width: 430, height: 932 },
] as const;

const DESKTOP = {
  host: "100.101.102.103:47823",
  fingerprint: "SHA256:q8V0cM1n4sZr6xYw2kLp9TtUe3HfGjB7aD5oRiNm0Qs",
};

/** A command that never answers: the screen stays on its waiting state. */
const PENDING = { __pending: true };

type Screen = {
  name: string;
  answers: Record<string, unknown>;
  /** Drives the screen from its first paint to the state judged. */
  reach: (page: Page) => Promise<void>;
  /** Whether this state is meant to draw an error surface. */
  hasError: boolean;
};

const SCREENS: readonly Screen[] = [
  {
    name: "pair",
    answers: { link_status: null },
    reach: async (page) => {
      await expect(
        page.getByRole("heading", { name: "Pair with your computer" }),
      ).toBeVisible();
      await page.getByText("More", { exact: true }).click();
      await expect(page.getByLabel("Phone name")).toBeVisible();
    },
    hasError: false,
  },
  {
    name: "pair-refused",
    answers: { link_status: null },
    reach: async (page) => {
      await page.getByText("More", { exact: true }).click();
      // An old-format link is refused on the phone itself, before any dial.
      await page
        .getByLabel("No camera? Paste the pairing link")
        .fill("http://100.101.102.103:47823/pair#t=old");
      await page.getByRole("button", { name: "Pair", exact: true }).click();
      await expect(page.locator('[data-tone="error"]')).toBeVisible();
    },
    hasError: true,
  },
  {
    name: "pair-connecting",
    answers: { link_status: null, link_pair: PENDING },
    reach: async (page) => {
      await page.getByText("More", { exact: true }).click();
      await page
        .getByLabel("No camera? Paste the pairing link")
        .fill("http://100.101.102.103:47823/pair#v=2&o=offer");
      await page.getByRole("button", { name: "Pair", exact: true }).click();
      await expect(
        page.getByRole("status").filter({ hasText: "Connecting" }),
      ).toBeVisible();
    },
    hasError: false,
  },
  {
    name: "locked",
    answers: {
      link_status: DESKTOP,
      phone_lock_state: { locked: true, enabled: true },
    },
    reach: async (page) => {
      await expect(
        page.getByRole("heading", { name: "Hylla is locked" }),
      ).toBeVisible();
    },
    hasError: false,
  },
  {
    name: "link-lost",
    answers: {
      link_status: DESKTOP,
      phone_lock_state: { locked: false, enabled: true },
      // The name iPhone Settings lists, which the Local Network line names.
      "plugin:app|name": "Hylla",
      link_open: {
        __reject: {
          kind: "unreachable",
          message: "No route to host",
          hint: "local-network",
        },
      },
    },
    reach: async (page) => {
      await expect(
        page.getByRole("button", { name: "Try again" }),
      ).toBeVisible();
    },
    hasError: true,
  },
  {
    name: "unreadable",
    answers: {
      link_status: { __reject: { kind: "corrupt", message: "pin: 3 bytes" } },
    },
    reach: async (page) => {
      await expect(
        page.getByRole("button", { name: "Forget link and pair again" }),
      ).toBeVisible();
    },
    hasError: true,
  },
];

async function freePort(): Promise<number> {
  return await new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() =>
        typeof address === "object" && address !== null
          ? resolve(address.port)
          : reject(new Error("no port")),
      );
    });
  });
}

let vite: ChildProcess | null = null;
let started: Promise<string> | null = null;

/**
 * ONE project, ONE server. The phone screens have no desktop viewport, and
 * every Vite in mobile mode shares the phone's dependency cache: two starting
 * at once re-optimize it out from under each other. Widths are covered inside
 * the test instead. Started on first use, so a project that skips every test
 * here starts nothing.
 */
test.describe.configure({ mode: "serial", timeout: 180_000 });

function phoneOrigin(): Promise<string> {
  started ??= startVite();
  return started;
}

async function startVite(): Promise<string> {
  const port = await freePort();
  const origin = `http://localhost:${port}`;
  const app = path.resolve(import.meta.dirname, "../..");
  // Detached, so the whole group — Vite and its esbuild children — goes on kill.
  vite = spawn(
    path.join(app, "node_modules/.bin/vite"),
    ["--mode", "mobile", "--port", String(port), "--strictPort"],
    { cwd: app, detached: true, stdio: ["ignore", "pipe", "pipe"] },
  );
  const log: string[] = [];
  vite.stdout?.on("data", (d) => log.push(String(d)));
  vite.stderr?.on("data", (d) => log.push(String(d)));
  const deadline = Date.now() + 60_000;
  for (;;) {
    if (vite.exitCode !== null) {
      throw new Error(`phone Vite exited ${vite.exitCode}:\n${log.join("")}`);
    }
    try {
      if ((await fetch(`${origin}/mobile.html`)).ok) return origin;
    } catch {
      // Not bound yet.
    }
    if (Date.now() > deadline) {
      throw new Error(
        `phone Vite never answered on ${origin}:\n${log.join("")}`,
      );
    }
    await new Promise((r) => setTimeout(r, 250));
  }
}

test.afterAll(() => {
  if (vite?.pid !== undefined && vite.exitCode === null) {
    process.kill(-vite.pid, "SIGTERM");
  }
  vite = null;
  started = null;
});

async function openPhone(page: Page, screen: Screen): Promise<void> {
  const origin = await phoneOrigin();
  await installTauriStub(page);
  await answerCommands(page, { question_link_take: null, ...screen.answers });
  // The first load pays the phone build's dependency optimization, and Vite
  // reloads once it finishes: drained here, so the screen judged is the page
  // that stays.
  await page.goto(`${origin}/mobile.html`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");
  await screen.reach(page);
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
}

const ERRORS = '[role="alert"], [data-tone="error"]';

for (const scheme of ["light", "dark"] as const) {
  test.describe(`phone screens, ${scheme} mode`, () => {
    test.use({ colorScheme: scheme });

    for (const screen of SCREENS) {
      test(`phone ${screen.name}: zero WCAG A/AA and target-size violations`, async ({
        page,
      }, testInfo) => {
        test.skip(
          testInfo.project.name !== "mobile-375x667",
          "phone screens are judged at phone widths inside this one project",
        );
        for (const phone of PHONES) {
          await page.setViewportSize(phone);
          await openPhone(page, screen);
          await expect(page.locator(ERRORS).first()).toBeAttached({
            attached: screen.hasError,
          });
          const name = `phone-${screen.name}-${phone.name}-${scheme}`;
          // The phone's own frame, as a person holds it; the judged page below
          // is grown to show everything at once.
          await page.screenshot({
            path: testInfo.outputPath(`${name}-as-seen.png`),
          });
          await judgePage(page, testInfo, name);
        }
      });
    }
  });
}

/** The tabs the phone's settings sheet shows (`visibleSettingsTabs`). */
const PHONE_SETTINGS_TABS = [
  "General",
  "Editor",
  "Themes",
  "Shortcuts",
  "Harnesses",
  "Prompts",
  "About & licences",
] as const;

/**
 * The paired phone's settings sheet, opened the way a person opens it: the
 * bar's Sidebar, then Settings at the sidebar's foot (DL-556 item 3: the top
 * bar's menu moved there). Served by the phone build, so the sheet is the embedded
 * settings with the phone's own classes and phone-only tab list. The page
 * under it is the desktop App the phone carries over its link, loaded here
 * straight rather than over a link; settings rows come from the live
 * devserver as in `a11y-settings.spec.ts`.
 */
async function openPhoneSettings(page: Page): Promise<void> {
  const origin = await phoneOrigin();
  await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES);
  await answerCommands(page, {
    pty_list_shells: [],
    wsl_list_distros: [],
    // The browser leg's answer: no theme authority serves this page.
    theme_authority_snapshot: null,
    // The phone app's own identity, which About shows.
    "plugin:app|name": "Hylla",
    "plugin:app|version": "0.0.0",
    "plugin:app|identifier": "app.hylla.fixture",
    // The phone's own store, fresh, answered as its store plugin shapes
    // replies: a flat null breaks the reads that destructure them.
    "plugin:store|load": 1,
    "plugin:store|get": [null, false],
    "plugin:store|entries": [],
    "plugin:store|keys": [],
    "plugin:store|values": [],
    "plugin:store|length": 0,
    "plugin:store|has": false,
  });
  const linked = await linkToBridge(page);
  await page.goto(`${origin}/`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");
  linked();
  // The phone app's own input sizing, which its entry loads and the desktop's
  // does not.
  await page.addStyleTag({ url: `${origin}/src/mobile/phoneInputs.css` });
  await page
    .getByRole("navigation", { name: "Main" })
    .getByRole("button", { name: "Sidebar", exact: true })
    .click();
  await page
    .getByRole("dialog", { name: "Sidebar" })
    .getByRole("button", { name: "Settings", exact: true })
    .click();
  await expect(page.locator(SHEET).getByRole("tablist")).toBeVisible({
    timeout: 30_000,
  });
}

const SHEET = '[data-slot="sheet-content"]';

/** The sheet's tab strip, which scrolls sideways on a phone. */
const STRIP = `${SHEET} [role="tablist"]`;

/**
 * The tabs the sheet's strip DRAWS a border on right now, read off computed
 * style: the tab a person reads as open, whatever `aria-selected` says.
 */
async function markedTabs(page: Page): Promise<string[]> {
  const borders = await page
    .locator(STRIP)
    .getByRole("tab")
    .evaluateAll((tabs) =>
      tabs.map((t) => ({
        name: (t.textContent ?? "").trim(),
        border: getComputedStyle(t).borderTopColor,
      })),
    );
  return borders.filter((b) => colourAlpha(b.border) > 0).map((b) => b.name);
}

/**
 * The line in the phone's IPC shim that holds desktop commands until a link,
 * as Vite serves it: types stripped.
 */
const UNLINKED = /let remote(?:: Invoker)? = disconnected;/;

/**
 * Serves the phone's IPC shim with the link already live, the page's Tauri
 * bridge standing in for the desktop at the far end. Without it every desktop
 * command refuses as not connected, and the sheet judged would be its errors.
 * The returned check fails loudly unless the shim was served, and held the
 * line rewritten.
 */
async function linkToBridge(page: Page): Promise<() => void> {
  let served: "no" | "rewritten" | "line missing" = "no";
  await page.route(/\/src\/mobile\/ipc\/routes\.ts(\?|$)/, async (route) => {
    const response = await route.fetch();
    const source = await response.text();
    if (!UNLINKED.test(source)) {
      served = "line missing";
      await route.fulfill({ response });
      return;
    }
    served = "rewritten";
    await route.fulfill({
      response,
      body: source.replace(
        UNLINKED,
        "let remote = (cmd, args, options) => window.__TAURI_INTERNALS__.invoke(cmd, args, options);",
      ),
    });
  });
  return () =>
    expect(served, `the phone's IPC shim ${UNLINKED}`).toBe("rewritten");
}

for (const scheme of ["light", "dark"] as const) {
  test(`phone settings sheet, ${scheme}: every tab, zero WCAG A/AA and target-size violations`, async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "phone screens are judged at phone widths inside this one project",
    );
    test.setTimeout(600_000);
    await page.emulateMedia({ colorScheme: scheme });
    for (const phone of PHONES) {
      await page.setViewportSize(phone);
      await openPhoneSettings(page);
      const sheet = page.locator(SHEET);
      await expect(sheet.getByRole("tab")).toHaveText([...PHONE_SETTINGS_TABS]);
      for (const label of PHONE_SETTINGS_TABS) {
        await page.setViewportSize(phone);
        await sheet.getByRole("tab", { name: label }).click();
        await expect(sheet.getByRole("tab", { name: label })).toHaveAttribute(
          "aria-selected",
          "true",
        );
        await settled(page);
        // Polled as text, so a failure names the error drawn.
        await expect
          .poll(() => sheet.locator(ERRORS).allTextContents())
          .toEqual([]);
        // What the screenshot and the scan see must mark the tab just opened,
        // and only it.
        expect(await markedTabs(page)).toEqual([label]);
        const slug = label.toLowerCase().replace(/[^a-z0-9]+/g, "-");
        const name = `phone-settings-${slug}-${phone.name}-${scheme}`;
        await page.screenshot({
          path: testInfo.outputPath(`${name}-as-seen.png`),
        });
        // The sheet covers the whole phone, opaque; the app under it cannot
        // show through, so it is hidden rather than confuse axe.
        const unhide = await hideBehindOpaqueModal(page, SHEET);
        // The strip scrolls sideways and is judged across its width below.
        await judgePage(page, testInfo, name, {
          include: SHEET,
          exclude: STRIP,
        });
        await unhide();
      }
      await page.setViewportSize(phone);
      const unhide = await hideBehindOpaqueModal(page, SHEET);
      await judgeSideways(
        page,
        testInfo,
        `phone-settings-tabs-${phone.name}-${scheme}`,
        STRIP,
      );
      await unhide();
    }
  });
}

/**
 * WCAG 1.4.1 / 1.4.11 on the phone's own strip, after a TAP moves the open
 * tab — the case a person meets, and the one the desktop check never makes:
 * it opens on its tab and never moves the mark.
 */
for (const scheme of ["light", "dark"] as const) {
  test(`phone settings sheet, ${scheme}: a tapped tab is marked at 3:1 or more against the strip`, async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "phone screens are judged at phone widths inside this one project",
    );
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize(PHONES[0]);
    await openPhoneSettings(page);
    const sheet = page.locator(SHEET);
    await sheet.getByRole("tab", { name: "Editor" }).click();
    await settled(page);
    expect(await markedTabs(page)).toEqual(["Editor"]);
    const mark = await selectionMark(
      page,
      sheet.getByRole("tablist"),
      sheet.getByRole("tab", { name: "Editor" }),
      sheet.getByRole("tab", { name: "General" }),
    );
    await sheet.getByRole("tablist").screenshot({
      path: testInfo.outputPath(`phone-tab-strip-${scheme}.png`),
    });
    await testInfo.attach(`phone-tab-mark-${scheme}.json`, {
      body: JSON.stringify(mark, null, 2),
      contentType: "application/json",
    });
    expect(mark.unselected, JSON.stringify(mark)).toBeLessThan(1.5);
    expect(mark.selected, JSON.stringify(mark)).toBeGreaterThanOrEqual(3);
  });
}

/**
 * Chromium has no `-apple-system-body`, so there is no iOS Text Size here to
 * follow and the phone's text must hold its design size. A probe that took its
 * size from the root it feeds shrank every rem to the engine's 6px floor, and
 * every scan above still passed on the 375px screen.
 */
test("phone text holds its design size where iOS Text Size does not exist", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "mobile-375x667",
    "phone screens are judged inside this one project",
  );
  const locked = SCREENS.find((s) => s.name === "locked");
  if (!locked) throw new Error("no locked screen");
  await openPhone(page, locked);
  // Long enough for a resize-driven shrink to run several rounds.
  for (let frame = 0; frame < 30; frame += 1) {
    await page.evaluate(
      () => new Promise<void>((done) => requestAnimationFrame(() => done())),
    );
  }
  const sizes = await page.evaluate(() => ({
    root: getComputedStyle(document.documentElement).fontSize,
    heading: getComputedStyle(document.querySelector("h1") as Element).fontSize,
  }));
  expect(sizes).toEqual({ root: "16px", heading: "20px" });
});

/**
 * KEYBOARD: a phone with a hardware keyboard, or Switch Control, walks the
 * pair screen by Tab. Every stop must show where it is.
 */
test("phone pair: every Tab stop shows a focus indicator", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "mobile-375x667",
    "phone screens are judged inside this one project",
  );
  const pair = SCREENS.find((s) => s.name === "pair");
  if (!pair) throw new Error("no pair screen");
  await openPhone(page, pair);
  const stops = await tabStops(page);
  await testInfo.attach("phone-pair-tab-stops.json", {
    body: JSON.stringify(stops, null, 2),
    contentType: "application/json",
  });
  expect(
    stops.length,
    `Tab reached too few stops:\n${JSON.stringify(stops, null, 2)}`,
  ).toBeGreaterThan(3);
  const unindicated = stops.filter(
    (s) => !s.focusVisible || !hasVisibleIndicator(s),
  );
  expect(
    unindicated,
    `stops with no visible focus indicator:\n${JSON.stringify(unindicated, null, 2)}`,
  ).toEqual([]);
});
