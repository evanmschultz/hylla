import { type ChildProcess, spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import path from "node:path";
import type { Page, TestInfo } from "@playwright/test";
import {
  answerCommands,
  BACKEND,
  SETTINGS_ROUTES,
  terminalSessions,
} from "./a11y-ipc";
import { phoneOrigin, stopPhoneVite } from "./phone-vite";
import { expect, test } from "./strict-page";
import { installTauriShellBridge, KANBAN_ROUTES } from "./tauri-shell-bridge";
import { installTauriStub } from "./tauri-stub";

/**
 * THE PHONE KEEPS THE LOOK IT HAD (card 17ff396b, "desktop yes, phone keep"):
 * the phone's text draws at the sizes it drew before one type scale came in.
 * Read off the phone build as the browser draws it, at the shipped base and
 * no iOS Text Size: the phone's own screens and the paired phone's settings
 * sheet, every text and its line.
 *
 * `MAIN` is what the phone build drew on main before the type scale, measured
 * by this same file run against that tree; `PHONE_SIZES_OUT` saves a run's
 * whole read for that comparison.
 */

const DESKTOP = {
  host: "100.101.102.103:47823",
  fingerprint: "SHA256:q8V0cM1n4sZr6xYw2kLp9TtUe3HfGjB7aD5oRiNm0Qs",
};

test.describe.configure({ mode: "serial", timeout: 180_000 });

/**
 * `PHONE_REF_APP` names another tree's `app` folder whose phone build is read
 * instead of this one's: how `MAIN` is measured, with this file's harness.
 */
const REF_APP = process.env.PHONE_REF_APP;
let refVite: ChildProcess | null = null;
let refStarted: Promise<string> | null = null;

async function refOrigin(app: string): Promise<string> {
  const port = 1400 + Math.floor(Math.random() * 400);
  const origin = `http://localhost:${port}`;
  refVite = spawn(
    path.join(app, "node_modules/.bin/vite"),
    ["--mode", "mobile", "--port", String(port), "--strictPort"],
    { cwd: app, detached: true, stdio: "ignore" },
  );
  const deadline = Date.now() + 60_000;
  for (;;) {
    try {
      if ((await fetch(`${origin}/mobile.html`)).ok) return origin;
    } catch {
      // Not bound yet.
    }
    if (Date.now() > deadline) throw new Error(`${app}'s Vite never answered`);
    await new Promise((r) => setTimeout(r, 250));
  }
}

function origin(): Promise<string> {
  if (REF_APP === undefined) return phoneOrigin();
  refStarted ??= refOrigin(REF_APP);
  return refStarted;
}

test.afterAll(() => {
  stopPhoneVite();
  if (refVite?.pid !== undefined && refVite.exitCode === null) {
    process.kill(-refVite.pid, "SIGTERM");
  }
});

type Text = { words: string; px: number; line: number; weight: number };

/** Every text drawn on screen: its words, size, line height and weight. */
async function texts(page: Page, within = "body"): Promise<Text[]> {
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
  return page.evaluate((root) => {
    const out: Text[] = [];
    const scope = document.querySelector(root);
    if (scope === null) throw new Error(`${root} is not drawn`);
    for (const el of scope.querySelectorAll("*")) {
      if (el.getClientRects().length === 0) continue;
      const cs = getComputedStyle(el);
      if (cs.visibility === "hidden") continue;
      const words = [...el.childNodes]
        .filter((n) => n.nodeType === Node.TEXT_NODE)
        .map((n) => n.textContent?.trim() ?? "")
        .join(" ")
        .trim();
      if (!words) continue;
      out.push({
        words: words.slice(0, 40),
        px: Number.parseFloat(cs.fontSize),
        line: Number.parseFloat(cs.lineHeight) || 0,
        weight: Number.parseFloat(cs.fontWeight),
      });
    }
    return out;
  }, within);
}

async function openPhone(
  page: Page,
  answers: Record<string, unknown>,
): Promise<void> {
  const at = await origin();
  await installTauriStub(page);
  await answerCommands(page, { question_link_take: null, ...answers });
  await page.goto(`${at}/mobile.html`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");
}

/** The phone's IPC shim with its link already live, as `a11y-phone.spec.ts`. */
const UNLINKED = /let remote(?:: Invoker)? = disconnected;/;

async function openPairedSettings(page: Page): Promise<void> {
  const at = await origin();
  await installTauriShellBridge(page, BACKEND, {
    ...SETTINGS_ROUTES,
    ...KANBAN_ROUTES,
  });
  await answerCommands(page, {
    pty_list_shells: [],
    wsl_list_distros: [],
    pty_sessions: terminalSessions(Date.now()),
    theme_authority_snapshot: null,
    // Nothing marked waits to send; unanswered, the board draws its error.
    markup_pending: [],
    // The computer's running terminals, as the phone lists them to pick.
    remote_sessions: [1, 2].map((id) => ({
      id,
      cols: 80,
      rows: 24,
      shell_pid: 40_000 + id,
    })),
    // Terminal 1's stream never comes: no screen has reached it, so it says it
    // is connecting and offers Reconnect. Every other terminal's attach
    // is answered, as the computer answers it, so its screen is live.
    remote_pty_attach: {
      __byArg: "id",
      values: { "1": { __pending: true } },
      otherwise: { cols: 80, rows: 24, typingWaitLimitMs: 10_000 },
    },
    "plugin:app|name": "Hylla",
    "plugin:app|version": "0.0.0",
    "plugin:app|identifier": "app.hylla.fixture",
    "plugin:store|load": 1,
    "plugin:store|get": [null, false],
    "plugin:store|entries": [],
    "plugin:store|keys": [],
    "plugin:store|values": [],
    "plugin:store|length": 0,
    "plugin:store|has": false,
  });
  await sendFirstScreen(page);
  await page.route(/\/src\/mobile\/ipc\/routes\.ts(\?|$)/, async (route) => {
    // Fetched on a connection of its own, closed after. Playwright's fetch
    // keeps sockets alive in one pool for the whole worker, and Vite's server
    // drops a socket idle for five seconds: a later load could be sent on a
    // socket Vite was closing (ECONNRESET).
    const response = await route.fetch({
      headers: { ...route.request().headers(), connection: "close" },
    });
    await route.fulfill({
      response,
      body: (await response.text()).replace(
        UNLINKED,
        "let remote = (cmd, args, options) => window.__TAURI_INTERNALS__.invoke(cmd, args, options);",
      ),
    });
  });
  await page.goto(`${at}/`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");
  await page.addStyleTag({ url: `${at}/src/mobile/phoneInputs.css` });
  await page
    .getByRole("navigation", { name: "Main" })
    .getByRole("button", { name: "Sidebar", exact: true })
    .click();
  await page
    .getByRole("dialog", { name: "Sidebar" })
    .getByRole("button", { name: "Settings", exact: true })
    .click();
  await expect(
    page.locator('[data-slot="sheet-content"]').getByRole("tablist"),
  ).toBeVisible({ timeout: 30_000 });
}

/** The terminal on the computer whose screen reaches the phone. */
const DRAWN = 2;

/**
 * Sends terminal {@link DRAWN}'s first screen down its attach's channel, as the
 * computer does once the attach is answered. Until a screen comes the phone
 * rightly shows only "Connecting…" and no control (DL-661 item 4), so a read of
 * the live terminal waits for it. Installed after `answerCommands`, so the
 * attach's own answer still comes from that table.
 */
async function sendFirstScreen(page: Page): Promise<void> {
  await page.addInitScript((drawn: number) => {
    const internals = (
      window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
          runCallback: (id: number, data: unknown) => unknown;
        };
      }
    ).__TAURI_INTERNALS__;
    const inner = internals.invoke;
    internals.invoke = async (cmd: string, args?: unknown) => {
      const a = (args ?? {}) as Record<string, unknown>;
      if (cmd !== "remote_pty_attach" || a.id !== drawn)
        return inner(cmd, args);
      const reply = await inner(cmd, args);
      // `__CHANNEL__:<callback id>`, the id the page registered for this view.
      const channel = Number(String(a.onData).split(":").pop());
      setTimeout(() => {
        internals.runCallback(channel, {
          index: 0,
          message: new TextEncoder().encode("% ").buffer,
        });
      }, 0);
      return reply;
    };
  }, DRAWN);
}

/**
 * What main's phone build drew, in px at the shipped base, for the body text a
 * person reads most: buttons, messages and the board's own controls. It drew
 * them at Tailwind's `text-sm`, 14 of a 12 base, and the phone keeps that.
 * Headings, column names and small text follow the one scale from there
 * (DL-598, DL-609), so they are read and saved but not held to main.
 * Reconnect is drawn over a mirrored terminal whose stream is away.
 */
const MAIN: Record<string, Record<string, number>> = {
  // No computer name is kept on this page, so the lock screen names none.
  locked: { Unlock: 14, "Unlock to reach Hylla.": 14 },
  app: { Keys: 14, Compose: 14, Dismiss: 14 },
  mirror: { Reconnect: 14 },
  board: { "New card": 14 },
};

/**
 * Where a picture goes: the run's own output, or `PHONE_SHOTS`, each name
 * labelled with `PHONE_SHOTS_LABEL` (which tree, before or after).
 */
function shot(info: TestInfo, name: string): string {
  const dir = process.env.PHONE_SHOTS;
  if (!dir) return info.outputPath(`phone-${name}.png`);
  const label = process.env.PHONE_SHOTS_LABEL ?? "run";
  return path.join(dir, `phone-${label}-${name}.png`);
}

test("the phone draws its text at the sizes it had", async ({ page }, info) => {
  test.skip(
    info.project.name !== "mobile-375x667",
    "the phone build, read once at a phone's width",
  );
  const read: Record<string, Text[]> = {};

  await openPhone(page, { link_status: null });
  await expect(
    page.getByRole("heading", { name: "Pair with your computer" }),
  ).toBeVisible();
  read.pair = await texts(page);
  await page.screenshot({ path: shot(info, "1-pair") });

  await openPhone(page, {
    link_status: DESKTOP,
    phone_lock_state: { locked: true, enabled: true },
  });
  await expect(
    page.getByRole("heading", { name: "Hylla is locked" }),
  ).toBeVisible();
  read.locked = await texts(page);
  await page.screenshot({ path: shot(info, "2-locked") });

  await openPairedSettings(page);
  read.settings = await texts(page, '[data-slot="sheet-content"]');
  await page.screenshot({ path: shot(info, "3-settings") });
  await page.keyboard.press("Escape");
  await expect(page.locator('[data-slot="sheet-content"]')).toHaveCount(0);

  // The phone owns no terminal, so it opens on the board (DL-645 item 1); its
  // terminal screen is one on the computer.
  const nav = page.getByRole("navigation", { name: "Main" });
  await nav.getByRole("button", { name: /^Terminals/ }).click();
  await page.getByRole("button", { name: "New terminal" }).click();
  // The list closes as the terminal opens; read only the terminal's screen.
  await expect(page.getByTestId("terminals-list")).toHaveCount(0);
  await expect(
    page.getByRole("toolbar", { name: "Terminal keys" }).first(),
  ).toBeVisible({ timeout: 30_000 });
  // This page has no live link, so New starts nothing (no `pty_open` is sent)
  // and the screen shown is the computer's terminal 2, mirrored. Control is
  // drawn only over a live screen, so its words prove the first screen came and
  // the cover went. Nobody has typed in it and the phone did not open it, so it
  // is the computer's.
  await expect(page.getByTestId("terminal-owner-blur").first()).toContainText(
    "Your computer has control.",
    { timeout: 30_000 },
  );
  await expect(page.getByText("Its first screen is on its way.")).toHaveCount(
    0,
  );
  read.app = await texts(page);
  await page.screenshot({ path: shot(info, "4-terminal") });

  // A terminal on the computer, mirrored here, whose stream never arrives.
  await nav.getByRole("button", { name: /^Terminals/ }).click();
  await page
    .getByTestId("terminal-rows")
    .getByRole("button", { name: /^hylla · zsh/ })
    .click();
  await expect(page.getByTestId("terminals-list")).toHaveCount(0);
  const notLive = page.getByTestId("mirror-not-live").filter({
    has: page.getByRole("button", { name: "Reconnect" }),
  });
  await expect(notLive.first()).toBeVisible({ timeout: 30_000 });
  // An empty grid is never called a last screen.
  await expect(notLive.first()).toContainText("Connecting to");
  await expect(notLive.first()).not.toContainText("last screen");
  read.mirror = await texts(page);
  await page.screenshot({ path: shot(info, "4b-mirror-not-live") });

  // Its name carries the count of what is new on the board.
  await nav.getByRole("button", { name: /^Board/ }).click();
  await expect(page.locator("[data-board-header]").first()).toBeVisible({
    timeout: 30_000,
  });
  read.board = await texts(page);
  await page.screenshot({ path: shot(info, "5-board") });

  await nav.getByRole("button", { name: "Sidebar", exact: true }).click();
  const drawer = page.getByRole("dialog", { name: "Sidebar" });
  await expect(drawer).toBeVisible();
  read.drawer = await texts(page, '[role="dialog"]');
  await page.screenshot({ path: shot(info, "6-sidebar") });

  const out = process.env.PHONE_SIZES_OUT;
  if (out) writeFileSync(out, JSON.stringify(read, null, 2));
  await info.attach("phone-sizes.json", {
    body: JSON.stringify(read, null, 2),
    contentType: "application/json",
  });

  // Each text main drew is drawn at the size it had.
  const off: string[] = [];
  for (const [screen, want] of Object.entries(MAIN)) {
    for (const [words, px] of Object.entries(want)) {
      const got = read[screen]?.find((t) => t.words === words);
      if (got === undefined) off.push(`${screen}: "${words}" not drawn`);
      else if (got.px !== px)
        off.push(`${screen}: "${words}" ${got.px}px, main ${px}px`);
    }
  }
  expect(off).toEqual([]);
});
