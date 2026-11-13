import { readFileSync } from "node:fs";
import path from "node:path";
import type { Locator, Page } from "@playwright/test";
import { boardDigest } from "../../src/lib/boardSync";
import {
  answerBoardDeliverySettings,
  answerCommands,
  BACKEND,
  SETTINGS_ROUTES,
  settled,
  terminalSessions,
} from "./a11y-ipc";
import {
  AxeBuilder,
  colourAlpha,
  hasVisibleIndicator,
  hideBehindOpaqueModal,
  judgePage,
  judgeSideways,
  selectionMark,
  tabStops,
} from "./a11y-scan";
import { shippedBoardSync } from "./board-sync-seed";
import { phoneOrigin, stopPhoneVite } from "./phone-vite";
import { pressOn } from "./press-on";
import { installPageRecovery, RECOVERY_HANDLER } from "./recovery-store";
import { expect, test } from "./strict-page";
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
  /** The console error the state's answers provoke on purpose, if any. */
  logs?: RegExp;
};

const SCREENS: readonly Screen[] = [
  {
    name: "pair",
    answers: { link_status: null },
    reach: async (page) => {
      await expect(
        page.getByRole("heading", { name: "Pair with your computer" }),
      ).toBeVisible();
      await pressOn(page, page.getByText("More", { exact: true }));
      await expect(page.getByLabel("Device name")).toBeVisible();
    },
    hasError: false,
  },
  {
    name: "pair-refused",
    answers: { link_status: null },
    reach: async (page) => {
      await pressOn(page, page.getByText("More", { exact: true }));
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
      await pressOn(page, page.getByText("More", { exact: true }));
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
    logs: /^hylla: this device's stored pairing is unreadable:.*pin: 3 bytes/,
  },
];

/**
 * ONE project, ONE server (`phone-vite.ts`). The phone screens have no desktop
 * viewport, so widths are covered inside the test instead, and a project that
 * skips every test here starts nothing.
 */
test.describe.configure({ mode: "serial", timeout: 180_000 });

test.afterAll(stopPhoneVite);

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
        browserErrors,
      }, testInfo) => {
        test.skip(
          testInfo.project.name !== "mobile-375x667",
          "phone screens are judged at phone widths inside this one project",
        );
        if (screen.logs) browserErrors.expect(screen.logs);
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
  "Terminal",
  "Sidebar",
  "Board",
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
    // The desktop's terminals, as the link carries them to the phone.
    pty_sessions: terminalSessions(Date.now()),
    // The same computer's running terminals, as the phone lists them: the
    // desktop always answers a list, never null.
    remote_sessions: [1, 2].map((id) => ({
      id,
      cols: 80,
      rows: 24,
      shell_pid: 40_000 + id,
    })),
    // The browser leg's answer: no theme authority serves this page.
    theme_authority_snapshot: null,
    // The phone app's own identity, which About shows.
    "plugin:app|name": "Hylla",
    "plugin:app|version": "0.0.0",
    "plugin:app|identifier": "app.hylla.fixture",
    // The phone's own store, fresh, answered as its store plugin shapes
    // replies: a flat null breaks the reads that destructure them.
    "plugin:store|load": 1,
    // What the phone shell seeds before the webview loads: what the phone
    // keeps while away (`mobile/src-tauri/src/offline.rs`).
    "plugin:store|get": {
      __byArg: "key",
      values: Object.fromEntries(
        Object.entries(SHIPPED_OFFLINE).map(([k, v]) => [k, [v, true]]),
      ),
      otherwise: [null, false],
    },
    "plugin:store|entries": [],
    "plugin:store|keys": [],
    "plugin:store|values": [],
    "plugin:store|length": 0,
    "plugin:store|has": false,
  });
  await answerBoardDeliverySettings(page);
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

/** The declaration the phone shell seeds into its own store. */
const SHIPPED_OFFLINE = JSON.parse(
  readFileSync(
    path.resolve(
      import.meta.dirname,
      "../../../mobile/src-tauri/defaults/phone-offline.json",
    ),
    "utf8",
  ),
) as Record<string, unknown>;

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
    // Fetched on a connection of its own, closed after. Playwright's fetch
    // keeps sockets alive in one pool for the whole worker, and Vite's server
    // drops a socket idle for five seconds: a later load in this loop, after a
    // scan, could be sent on a socket Vite was closing (ECONNRESET).
    const response = await route.fetch({
      headers: { ...route.request().headers(), connection: "close" },
    });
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
 * The screens the settings sheet's Close must clear, in points: what each
 * edge of the glass gives to the status bar, the notch and the home bar.
 * `captured` is the phone the proof shots were taken on, read off them: the
 * notch and clock stand in a strip down its right side and nothing is taken
 * at the top, which is where Close sat under the clock.
 */
const INSET_SCREENS = [
  {
    name: "375x667",
    width: 375,
    height: 667,
    top: 20,
    right: 0,
    bottom: 0,
    left: 0,
  },
  {
    name: "393x852",
    width: 393,
    height: 852,
    top: 62,
    right: 0,
    bottom: 34,
    left: 0,
  },
  {
    name: "852x393",
    width: 852,
    height: 393,
    top: 0,
    right: 62,
    bottom: 21,
    left: 62,
  },
  {
    name: "captured",
    width: 466,
    height: 678,
    top: 0,
    right: 84,
    bottom: 21,
    left: 0,
  },
] as const;

test("phone settings sheet: Close stands clear of every inset, 44 points or more", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "mobile-375x667",
    "phone screens are judged at phone widths inside this one project",
  );
  await page.setViewportSize(INSET_SCREENS[0]);
  await openPhoneSettings(page);
  const close = page.locator(SHEET).getByRole("button", { name: "Close" });
  for (const screen of INSET_SCREENS) {
    await page.setViewportSize(screen);
    await page.evaluate((s) => {
      const root = document.documentElement.style;
      root.setProperty("--safe-top", `${s.top}px`);
      root.setProperty("--safe-right", `${s.right}px`);
      root.setProperty("--safe-bottom", `${s.bottom}px`);
      root.setProperty("--safe-left", `${s.left}px`);
    }, screen);
    await settled(page);
    await page.screenshot({
      path: testInfo.outputPath(`phone-settings-close-${screen.name}.png`),
    });
    const box = await close.boundingBox();
    expect(box, `Close is drawn at ${screen.name}`).not.toBeNull();
    if (box === null) return;
    // Soft: one run names every screen Close fails on, not only the first.
    const where = `${screen.name}: ${JSON.stringify(box)}`;
    expect.soft(box.y, where).toBeGreaterThanOrEqual(screen.top);
    // The sheet takes the whole screen: Close sits just below the status
    // bar, never a second status bar's height further down with the page
    // behind showing above the sheet.
    expect.soft(box.y, where).toBeLessThanOrEqual(screen.top + 8);
    expect.soft(box.x, where).toBeGreaterThanOrEqual(screen.left);
    expect
      .soft(box.x + box.width, where)
      .toBeLessThanOrEqual(screen.width - screen.right);
    expect
      .soft(box.y + box.height, where)
      .toBeLessThanOrEqual(screen.height - screen.bottom);
    expect.soft(box.width, where).toBeGreaterThanOrEqual(44);
    expect.soft(box.height, where).toBeGreaterThanOrEqual(44);
    // What a finger presses there is Close itself, not what is drawn over it.
    const hit = await page.evaluate(
      ({ x, y }) =>
        document.elementFromPoint(x, y)?.closest("button")?.textContent,
      { x: box.x + box.width / 2, y: box.y + box.height / 2 },
    );
    expect.soft(hit, where).toBe("Close");
  }
});

/** The folder the card's file is in on the desktop. */
const MARKUP_FOLDER = "/Users/someone/project/.hylla/attachments";

/** What the desktop refuses a marked copy's save with, per case. */
const MARKUP_REFUSALS = {
  "not-open": {
    error: "That folder is outside the folders open in Hylla.",
    detail: `Folder: ${MARKUP_FOLDER}`,
    open_folder: MARKUP_FOLDER,
  },
  "no-folder": {
    error:
      "This folder is not in a git repository. Choose a folder for its attachments.",
    detail: "Project: /Users/someone/notes",
    choose_folder_for: "/Users/someone/notes",
  },
} as const;

/**
 * The phone build's board over a link, every command answered in the page:
 * the desktop's with a card holding one picture, whose marked copy's save is
 * refused with `refusal` in the shape `attachment_save.rs` sends, and no
 * draft kept for it; the phone's
 * own markup commands as `mobile/src-tauri/src/markup.rs` answers, the native
 * drawing screen having kept one marked copy. A command nobody answers is recorded
 * and refused, and the caller fails on the list.
 */
async function openPhoneMarkup(
  page: Page,
  refusal: Record<string, string>,
): Promise<() => Promise<string[]>> {
  const origin = await phoneOrigin();
  await installPageRecovery(page);
  await page.addInitScript(
    ([folder, refused, digest, boardSync, recoveryHandler]) => {
      // A 1x1 PNG, so the sheet draws the copy as the phone does.
      const png = new Uint8Array(
        (
          "89504e470d0a1a0a0000000d4948445200000001000000010806000000" +
          "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201e2b7e3" +
          "a10000000049454e44ae426082"
        )
          .match(/../g)
          ?.map((h) => Number.parseInt(h, 16)) ?? [],
      );
      const inked = png;
      const cardId = "hylla.work@main/card/shots";
      const shotId = "hylla.work@main/attachment/shot";
      const card = {
        id: cardId,
        title: "The title is cut off",
        column: "backlog",
        branch: null,
        body: "",
        version: "v1",
        author: "orchestrator",
        created_seq: 1,
        topped_seq: 1,
        updated_seq: 1,
        comments: [],
        questions: [],
        outcomes: [],
        attachments: [
          {
            attachment_id: shotId,
            file_name: "shot.png",
            size: png.byteLength,
            sha256: "a".repeat(64),
            media_type: "image/png",
            author: "orchestrator",
            added_at: "2026-10-07T12:00:00Z",
            folder,
          },
        ],
      };
      // Kept on the phone as the drawing screen leaves it after Done: the
      // sheet is the phone's from there on, and the native screen is not.
      let staged: Record<string, unknown> | null = {
        id: "shots-markup",
        card_id: cardId,
        attachment_id: shotId,
        file_name: "shot.png",
        media_type: "image/png",
        folder,
        copies: [{ name: "shot-markup.png", size: inked.byteLength }],
      };
      const unanswered: string[] = [];
      const w = window as unknown as Record<string, unknown>;
      w.__unanswered = unanswered;
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
      const callbacks = new Map<number, (data: unknown) => unknown>();
      w.__TAURI_INTERNALS__ = {
        metadata: {
          currentWindow: { label: "main" },
          currentWebview: { windowLabel: "main", label: "main" },
        },
        transformCallback: (cb?: (d: unknown) => unknown) => {
          const id = Math.floor(Math.random() * 2 ** 31);
          callbacks.set(id, (d) => cb?.(d));
          return id;
        },
        unregisterCallback: (id: number) => callbacks.delete(id),
        invoke: async (
          cmd: string,
          args: Record<string, unknown> | Uint8Array,
          options?: { headers?: Record<string, string> },
        ) => {
          const a = (args ?? {}) as Record<string, unknown>;
          // The page starts the recovery store on mount. This context's own
          // store answers, as the shared rig's does (`recovery-store.ts`).
          if (cmd.startsWith("hylla_recovery_")) {
            const recovery = w[recoveryHandler] as
              | ((cmd: string, args: Record<string, unknown>) => unknown)
              | undefined;
            if (recovery === undefined) {
              unanswered.push(cmd);
              throw `the page's recovery store is not installed for ${cmd}`;
            }
            return recovery(cmd, a);
          }
          switch (cmd) {
            case "plugin:store|load":
              return 1;
            case "plugin:store|get":
              return [null, false];
            case "plugin:store|entries":
            case "plugin:store|keys":
            case "plugin:store|values":
              return [];
            case "plugin:store|length":
              return 0;
            case "plugin:store|has":
              return false;
            case "plugin:event|listen":
              return 1;
            case "plugin:event|unlisten":
              return null;
            case "hylla_kanban_board":
              return {
                columns: [
                  { name: "backlog", position: 0 },
                  { name: "ready", position: 1 },
                ],
                runs: [],
                cards: [],
                free_cards: [card],
                recipients_default: ["lead"],
              };
            case "hylla_kanban_board_since":
              // The light list, whole: the board above, as the desktop's
              // changes carry it, with the digest the desktop computes.
              return {
                at: 1,
                since: 0,
                store_id: "phone-a11y",
                ids_digest: digest,
                open_count: 1,
                person: null,
                cards: [],
                free_cards: [card],
                removed: [],
                archived: [],
                archived_count: 0,
                columns: [
                  { name: "backlog", position: 0 },
                  { name: "ready", position: 1 },
                ],
                orders: {},
                runs: [],
                recipients_default: ["lead"],
                looks: {
                  archived_lane_shown: false,
                  card_kinds: [],
                  entry_labels: [],
                  colours: [],
                },
                held: {},
              };
            case "hylla_board_sync_settings":
              return boardSync;
            case "hylla_kanban_card":
              return { card: null, free_card: card };
            case "hylla_kanban_board_mark":
              return { mark: "1" };
            case "hylla_workflow_events":
              return { items: [], truncated: false };
            case "hylla_board_search":
              return {
                at_seq: 1,
                cards: [],
                matched: 0,
                truncated: false,
                next_cursor: null,
                modes: ["keyword"],
              };
            case "hylla_attachment_trust":
              return {
                attachment_id: shotId,
                state: "trusted",
                file_name: "shot.png",
                path: `${folder}/shot.png`,
                size: png.byteLength,
                media_type: "image/png",
                sha256: "a".repeat(64),
                attached_by: "orchestrator",
                attached_to: "card",
              };
            case "hylla_attachment_read":
              return png.slice(Number(a.offset ?? 0)).buffer;
            case "hylla_attachment_place":
            case "hylla_attachment_save":
              throw JSON.stringify(refused);
            case "hylla_draft_get":
              // No draft is kept for the card: `Option::None` from
              // `hylla_fe_api::drafts::kanban_draft_get`. The sheet saves and
              // clears none, so a save or clear reaching here fails as
              // unanswered.
              return null;
            case "markup_stage": {
              const head = options?.headers?.["hylla-markup"] ?? "{}";
              staged = { ...JSON.parse(head), copies: [] };
              return staged;
            }
            case "markup_open":
              staged = {
                ...staged,
                copies: [{ name: "shot-markup.png", size: inked.byteLength }],
              };
              return staged;
            case "markup_pending":
              return staged === null ? [] : [staged];
            case "markup_read":
              return inked.slice().buffer;
            case "markup_discard":
              staged = null;
              return null;
            default:
              unanswered.push(cmd);
              throw `the page answers no ${cmd}`;
          }
        },
      };
    },
    [
      MARKUP_FOLDER,
      refusal,
      // The one card above, as the desktop's digest counts it.
      boardDigest([["hylla.work@main/card/shots", 0]]),
      shippedBoardSync(),
      RECOVERY_HANDLER,
    ] as const,
  );
  const linked = await linkToBridge(page);
  await page.goto(`${origin}/kanban.html`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");
  linked();
  await page.addStyleTag({ url: `${origin}/src/mobile/phoneInputs.css` });
  return () =>
    page.evaluate(
      () => (window as unknown as { __unanswered: string[] }).__unanswered,
    );
}

/**
 * The phone's "What should change?" sheet when the Mac refuses the marked
 * copy: it says what to do ON THE MAC and keeps the drawing and the words, at
 * both phone widths, in light and dark. The Mac's refusal is the stand-in
 * here; its shape is the Rust tests' (`attachment_save.rs`, `router.rs`).
 */
for (const scheme of ["light", "dark"] as const) {
  for (const [reason, refusal] of Object.entries(MARKUP_REFUSALS)) {
    test(`phone markup sheet, ${reason}, ${scheme}: says what to do on the Mac, zero WCAG A/AA and target-size violations`, async ({
      page,
    }, testInfo) => {
      test.skip(
        testInfo.project.name !== "mobile-375x667",
        "phone screens are judged at phone widths inside this one project",
      );
      await page.emulateMedia({ colorScheme: scheme });
      for (const phone of PHONES) {
        await page.setViewportSize(phone);
        const unanswered = await openPhoneMarkup(page, refusal);
        // Mark up is native: drawing comes first, and this sheet only after
        // Done, with the copy kept on the phone. The board offers that copy.
        await page
          .getByTestId("unsent-markup")
          .getByRole("button", { name: "Send", exact: true })
          .click();
        const sheet = page.getByTestId("markup-sheet");
        await expect(sheet).toBeVisible({ timeout: 30_000 });
        await sheet
          .getByRole("textbox", { name: "Comment" })
          .fill("The title is cut off here.");
        const send = sheet.getByRole("button", { name: "Send", exact: true });
        let said: Locator;
        if (reason === "not-open") {
          // Asked of the Mac before any press: Send is held, its reason read
          // with it, and a press sends nothing.
          said = sheet.getByTestId("composer-held");
          await expect(said).toHaveText(
            `Hylla on your Mac can't save this copy. The folder ${MARKUP_FOLDER} isn't open there. On your Mac, open it in Hylla, then come back here.`,
          );
          await expect(send).toHaveAttribute("aria-disabled", "true");
          await expect(send).toHaveAttribute(
            "aria-describedby",
            (await said.getAttribute("id")) ?? "",
          );
        } else {
          await send.click();
          said = sheet.locator('[data-tone="error"]');
          await expect(said).toContainText("Comment not saved");
          await expect(said).toContainText(
            "Hylla on your Mac can't save this copy. Files from /Users/someone/notes need a folder inside its .hylla folder. On your Mac, add a file to a card and choose one there when Hylla asks, then press Send again.",
          );
          await expect(said).toContainText("Your drawing and text are kept.");
        }
        await expect(said).not.toContainText("outside the folders");
        await expect(said).not.toContainText("Choose a folder for");
        await expect(
          sheet.getByRole("textbox", { name: "Comment" }),
        ).toHaveValue("The title is cut off here.");
        await expect(sheet.getByText("shot-markup.png")).toBeVisible();
        // What it says is on screen, not below the phone's fold.
        await said.scrollIntoViewIfNeeded();
        await settled(page);
        const name = `phone-markup-${reason}-${phone.name}-${scheme}`;
        await page.screenshot({
          path: testInfo.outputPath(`${name}-as-seen.png`),
        });
        // The sheet, as `board-markup.spec.ts` judges the Mac's: the dimmed
        // board shows beside it, so axe leaves the contrast of text over the
        // sheet's edge unjudged, and the screenshot above is read for it.
        const axe = await new AxeBuilder({ page })
          .include('[data-testid="markup-sheet"]')
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
          .analyze();
        expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual(
          [],
        );
        expect(await unanswered()).toEqual([]);
      }
    });
  }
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
  // The shipped base, 12: the root stays the browser's own, and the page
  // title is the page role, 1.5 times the phone's text base, 14 (DL-598,
  // `PHONE_TEXT_SCALE`).
  expect(sizes).toEqual({ root: "16px", heading: "21px" });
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
