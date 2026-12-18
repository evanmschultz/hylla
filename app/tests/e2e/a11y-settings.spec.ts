import { readFileSync } from "node:fs";
import path from "node:path";
import type { Page } from "@playwright/test";
import type { PairingView } from "../../src/features/pairing/PairingPanel";
import type {
  PhoneLinkSettings,
  PhoneLinkSettingsView,
} from "../../src/features/pairing/PhoneLinkSettings";
import {
  answerAttachmentLimits,
  answerBoardDeliverySettings,
  answerBoardSearchSettings,
  answerBoardSessions,
  answerCommands,
  BACKEND,
  SETTINGS_ROUTES,
  settled,
  terminalSessions,
} from "./a11y-ipc";
import {
  assertClean,
  hasVisibleIndicator,
  judgePage,
  MAX_PASS,
  revealAll,
  scanRevealed,
  scanWithTargets,
  selectionMark,
  tabStops,
} from "./a11y-scan";
import { pressTab } from "./focus-tab";
import { pressOn } from "./press-on";
import { expect, test } from "./strict-page";
import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * Automated accessibility floor (Rule Zero) for the Settings window and the
 * desktop's pairing surfaces, on the LIVE devserver.
 *
 * THE CLAIM, per test: zero WCAG 2.0–2.1 A/AA violations PLUS zero WCAG 2.2
 * target-size violations over the WHOLE settings document — tab strip and
 * section together, no region scope. Every tab is scanned, because a tab
 * nobody opens in a gate is a tab nobody checks.
 *
 * Settings rows come from the devserver's real settings.db through the shell
 * bridge. The phone-link and pairing commands have no devserver route — they
 * are the desktop's native side — so those answer from typed fixtures shaped
 * like the Rust views they name. A scan of them says how the pairing screens
 * RENDER those answers, never how the link behaves.
 */

const NOW = 1_790_000_000;

const QR_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 21 21" shape-rendering="crispEdges">' +
  '<rect width="21" height="21" fill="#fff"/>' +
  '<path fill="#000" d="M0 0h7v7H0zM14 0h7v7h-7zM0 14h7v7H0zM9 9h3v3H9zM15 15h2v2h-2z"/>' +
  "</svg>";

/** What this release ships, read from the files `hylla-settings` compiles in. */
function seed<T>(name: string): T {
  return JSON.parse(
    readFileSync(
      path.resolve(
        import.meta.dirname,
        "../../../crates/hylla-settings/seed",
        name,
      ),
      "utf8",
    ),
  ) as T;
}

const SHIPPED = seed<PhoneLinkSettings>("phone_link.json");

/** `VIEW_AND_TYPE` in `src-tauri/src/phone_link.rs`, a constant no file holds. */
const VIEW_AND_TYPE = [
  "remote_sessions",
  "theme_authority_snapshot",
  "remote_pty_attach",
  "terminal_owner",
  "terminal_take",
  "pty_write",
  "pty_resize",
  "plugin:event|listen",
  "plugin:event|unlisten",
  "desktop_name",
];

const LISTEN = "100.101.102.103:47823";

type PhoneLinkView = PhoneLinkSettingsView;

/** `PhoneLinkSettingsView` with no row saved: the link is off. */
const LINK_OFF: PhoneLinkView = {
  settings: null,
  unreadable: null,
  listening: false,
  stopped: false,
  problem: null,
  shipped: SHIPPED,
  fullAppCommands: seed<string[]>("phone_link_full_app.json"),
  // Empty while the row lets a phone start nothing, as here.
  missingShipped: [],
  suggestedPort: seed<number>("phone_link_suggested_port.json"),
  alwaysAllowed: VIEW_AND_TYPE,
};

/** The shipped row turned on at one address, and listening there. */
const LINK_ON: PhoneLinkView = {
  ...LINK_OFF,
  settings: { ...SHIPPED, enabled: true, listen: LISTEN },
  listening: true,
};

/** The listener's own refusal, as `server.rs` words it. */
const LISTEN_FAULT = `Can't listen on ${LISTEN}. This computer doesn't have that address. Choose Change address.`;

/** On, but nothing listens: the fault is the line under the switch. */
const LINK_FAILED: PhoneLinkView = {
  ...LINK_ON,
  listening: false,
  problem: LISTEN_FAULT,
};

const FINGERPRINT = "SHA256:q8V0cM1n4sZr6xYw2kLp9TtUe3HfGjB7aD5oRiNm0Qs";

type PairingOn = Extract<PairingView, { state: "on" }>;

/** `null`: the link is on but not listening, so the view refuses. */
type Pairing = PairingView | null;

const PAIRING_ON: PairingOn = {
  state: "on",
  link: "http://100.101.102.103:47823/pair#v=2&o=offer",
  qrSvg: QR_SVG,
  camera: { kind: "ready", svg: QR_SVG },
  expiresAtUnix: NOW + 600,
  fingerprint: FINGERPRINT,
  devices: [],
  autoRevoked: [],
  requests: [],
  removedProblem: null,
};

/** Every row the pairing panel can draw at once. */
const PAIRING_BUSY: PairingOn = {
  ...PAIRING_ON,
  devices: [
    {
      id: "dev-1",
      label: "Work iPhone",
      enrolledAt: NOW - 86_400,
      expiresAt: NOW + 30 * 86_400,
      fingerprint: FINGERPRINT,
      lastFault: { kind: "wrongKey", atUnix: NOW - 60 },
      routes: ["tailscale"],
    },
  ],
  autoRevoked: [{ label: "Old iPad", fingerprint: FINGERPRINT, failures: 5 }],
  requests: [
    { id: "req-1", label: "iPhone 17", fingerprint: FINGERPRINT, code: "4829" },
  ],
  // `REMOVED_UNREAD` in `src-tauri/src/lib.rs`, then the setting and its error.
  removedProblem:
    "The list of removed devices can't be read. A device removed while it was off may not be told so.\nsettings `phone_link_removed`: corrupt row: not a 64-hex device key: not-a-key",
};

const NETWORK_CHECK_SHIPPED = { everyMs: 1000, shippedMs: 1000, problem: null };

/** A stored check under the 250 ms advice line, as Settings › Pairing shows it. */
const NETWORK_CHECK_COSTLY = { everyMs: 100, shippedMs: 1000, problem: null };

/** The network check row missing, as Settings › Pairing names it. */
const NETWORK_CHECK_MISSING = {
  everyMs: null,
  shippedMs: 1000,
  problem:
    "The network check is missing, so a network change is seen late.\nsettings `phone_link_network_check` has no row. Save a value to add it.",
};

/**
 * Native answers every settings tab may ask for on mount, each as its command
 * in `src-tauri/src/lib.rs` would give it for the same desktop: the waiting
 * phones are the ones the pairing view lists, the fault is the one the link
 * view reports, and a link that is on but not listening shows no code at all
 * — `remote_pairing_show` refuses with the fault instead.
 */
function nativeAnswers(
  link: PhoneLinkView,
  pairing: Pairing,
): Record<string, unknown> {
  return {
    pty_list_shells: [],
    wsl_list_distros: [],
    pty_sessions: terminalSessions(Date.now()),
    remote_link_settings_show: link,
    remote_link_addresses: [
      { kind: "tailscale", ip: "100.101.102.103", take: true },
      { kind: "lan", ip: "192.168.1.20", take: true },
    ],
    // `RoutesView` in `src-tauri/src/lib.rs`: the shipped row, a paired device's
    // own, on a computer on both networks.
    remote_link_routes_show: {
      routes: {
        next: ["lan", "tailscale"],
        devices: { "dev-1": ["tailscale"] },
      },
      shipped: { next: ["lan", "tailscale"], devices: {} },
      onThisComputer: ["lan", "tailscale"],
    },
    // `NetworkCheckView` in `src-tauri/src/lib.rs`: the shipped row.
    remote_link_network_check_show: NETWORK_CHECK_SHIPPED,
    remote_pairing_show: pairing ?? { __reject: link.problem },
    remote_pairing_panel: null,
    remote_pairing_offering: null,
    remote_connections: [],
    remote_paused: false,
    remote_link_fault: link.listening ? null : link.problem,
    remote_pair_requests:
      pairing !== null && pairing.state === "on" ? pairing.requests : [],
  };
}

/**
 * `visibleSettingsTabs()` on the desktop (`src/modules/settings/settingsSheet.ts`)
 * and their labels. Agents is hidden while the in-app chat is; the test below
 * fails if the strip and this list ever part.
 */
const TABS = [
  ["general", "General"],
  ["editor", "Editor"],
  ["terminals", "Terminal"],
  ["sidebar", "Sidebar"],
  ["board", "Board"],
  ["themes", "Themes"],
  ["shortcuts", "Shortcuts"],
  ["models", "Models"],
  ["harness", "Harnesses"],
  ["prompts", "Prompts"],
  ["pairing", "Pairing"],
  ["trust", "Trusted folders"],
  ["about", "About & licences"],
] as const;

async function openSettings(
  page: Page,
  tab: string,
  label: string,
  link: PhoneLinkView = LINK_ON,
  pairing: Pairing = PAIRING_ON,
  /** Native answers in place of the ones above, for one state a test draws. */
  over: Record<string, unknown> = {},
): Promise<void> {
  await installTauriShellBridge(page, BACKEND, SETTINGS_ROUTES);
  await answerCommands(page, {
    ...nativeAnswers(link, pairing),
    ...over,
    // The route's rows are whatever other specs stored a moment ago, so the
    // trust list is a fixed one — one row of each decision, so both row
    // shapes and their Remove buttons are drawn and judged.
    hylla_trust_list: {
      items: [
        {
          path: "/Users/someone/code/trusted-repo",
          kind: "repo",
          decision: "trusted",
          decided_at: "2026-09-01T10:00:00Z",
        },
        {
          path: "/Users/someone/code/untrusted-repo",
          kind: "repo",
          decision: "denied",
          decided_at: "2026-09-02T10:00:00Z",
        },
      ],
      truncated: false,
    },
    // The same for the files below the folders: one row of each decision.
    hylla_file_trust_list: [
      {
        path: "/Users/someone/papers/trusted-paper.pdf",
        decision: "trusted",
        decided_at: 1_788_256_800,
      },
      {
        path: "/Users/someone/inbox/untrusted-scan.pdf",
        decision: "denied",
        decided_at: 1_788_343_200,
      },
    ],
  });
  await answerAttachmentLimits(page);
  await answerBoardDeliverySettings(page);
  await answerBoardSearchSettings(page);
  await answerBoardSessions(page);
  await page.goto(`/settings.html?tab=${tab}`);
  await expect(page.getByRole("tab", { name: label })).toHaveAttribute(
    "aria-selected",
    "true",
    { timeout: 30_000 },
  );
  await settled(page);
}

const ERRORS = '[role="alert"], [data-tone="error"]';

test.describe("settings and pairing accessibility floor", () => {
  test.describe.configure({ timeout: 120_000 });

  // A tab the strip shows and this list lacks is a tab no scan opens.
  test("the scans cover every tab the strip shows", async ({ page }) => {
    await openSettings(page, "general", "General");
    await expect(page.getByRole("tab")).toHaveText(TABS.map(([, l]) => l));
  });

  // Contrast is a property of the palette, and each mode draws its own: a pass
  // in one says nothing about the other.
  for (const scheme of ["light", "dark"] as const) {
    test.describe(`${scheme} mode`, () => {
      test.use({ colorScheme: scheme });

      for (const [tab, label] of TABS) {
        test(`settings ${tab}: zero WCAG A/AA and target-size violations`, async ({
          page,
        }, testInfo) => {
          await openSettings(page, tab, label);
          // The scan judges the working screen, not an error standing in for it.
          // Polled as text, so a failure names the error drawn.
          await expect
            .poll(() => page.locator(ERRORS).allTextContents())
            .toEqual([]);
          await judgePage(page, testInfo, `settings-${tab}-${scheme}`);
        });
      }

      /**
       * WCAG 1.4.1 / 1.4.11: which tab is open must show by more than a small
       * change in text colour, with a mark of at least 3:1 against the strip.
       * Every label passes contrast on its own, so axe never sees this.
       */
      test("the open tab is marked at 3:1 or more against the strip", async ({
        page,
      }, testInfo) => {
        await openSettings(page, "general", "General");
        const mark = await selectionMark(
          page,
          page.getByRole("tablist"),
          page.getByRole("tab", { name: "General" }),
          page.getByRole("tab", { name: "Editor" }),
        );
        await page
          .getByRole("tablist")
          .screenshot({ path: testInfo.outputPath(`tab-strip-${scheme}.png`) });
        await testInfo.attach(`tab-mark-${scheme}.json`, {
          body: JSON.stringify(mark, null, 2),
          contentType: "application/json",
        });
        // The reference really is the bare strip: an unselected tab has no mark.
        expect(mark.unselected, JSON.stringify(mark)).toBeLessThan(1.5);
        expect(mark.selected, JSON.stringify(mark)).toBeGreaterThanOrEqual(3);
      });

      /**
       * Every state the pairing tab draws beyond the plain code: the link off, a
       * phone waiting for Allow, a paired phone with a fault, a phone Hylla
       * unpaired, More settings open, and the link failing to start.
       */
      for (const state of [
        {
          name: "off",
          link: LINK_OFF,
          pairing: { state: "off" },
          hasError: false,
        },
        {
          name: "asking",
          link: LINK_ON,
          pairing: PAIRING_BUSY,
          hasError: true,
        },
        {
          name: "failed",
          link: LINK_FAILED,
          pairing: null,
          hasError: true,
        },
        {
          name: "network-check-missing",
          link: LINK_ON,
          pairing: PAIRING_ON,
          hasError: true,
          over: { remote_link_network_check_show: NETWORK_CHECK_MISSING },
        },
        {
          // Advice, not a fault: the cost line is read, and no error is drawn.
          name: "network-check-costly",
          link: LINK_ON,
          pairing: PAIRING_ON,
          hasError: false,
          over: { remote_link_network_check_show: NETWORK_CHECK_COSTLY },
        },
      ] satisfies {
        name: string;
        link: PhoneLinkView;
        pairing: Pairing;
        hasError: boolean;
        over?: Record<string, unknown>;
      }[]) {
        test(`pairing ${state.name}: zero WCAG A/AA and target-size violations`, async ({
          page,
        }, testInfo) => {
          await openSettings(
            page,
            "pairing",
            "Pairing",
            state.link,
            state.pairing,
            "over" in state ? state.over : {},
          );
          const more = page.getByTestId("pairing-more");
          await pressOn(page, more.getByText("More settings", { exact: true }));
          await expect(
            more.locator("[data-fold-press]").first(),
          ).toHaveAttribute("aria-expanded", "true");
          if (state.name === "asking") {
            await expect(page.getByTestId("pairing-request")).toBeVisible();
            await expect(page.getByTestId("pairing-device")).toBeVisible();
          }
          if (state.name === "network-check-missing") {
            await expect(
              page.getByTestId("network-check-problem"),
            ).toBeVisible();
          }
          if (state.name === "network-check-costly") {
            const cost = page.getByTestId("network-check-cost");
            await expect(cost).toBeVisible();
            await expect(cost).toHaveText(
              "Under 250 ms uses more CPU. At 1 ms it used about 30% of one core.",
            );
            await page.getByTestId("network-check").screenshot({
              path: testInfo.outputPath(`network-check-costly-${scheme}.png`),
            });
          }
          // An error surface exactly where this state is meant to draw one.
          await expect(page.locator(ERRORS).first()).toBeAttached({
            attached: state.hasError,
          });
          await judgePage(page, testInfo, `pairing-${state.name}-${scheme}`);
        });
      }
    });
  }

  for (const [action, announcement] of [
    ["Deny", "Denied. New code shown."],
    ["Pair another device", "Pairing code shown for another device."],
  ] as const) {
    test(`pairing: ${action} fills an existing status in the accessibility tree`, async ({
      page,
    }) => {
      const paired = { ...PAIRING_ON, devices: PAIRING_BUSY.devices };
      await openSettings(
        page,
        "pairing",
        "Pairing",
        LINK_ON,
        action === "Deny" ? PAIRING_BUSY : paired,
        {
          remote_connections: [
            { connection: 1, deviceId: "dev-1", label: "Work iPhone" },
          ],
          remote_pairing_decide: paired,
        },
      );
      const status = page.getByTestId("pairing-code-status");
      await expect(status).toHaveRole("status");
      const button = page.getByRole("button", { name: action, exact: true });
      await expect(button).toBeVisible();
      await expect(status).toBeEmpty();
      expect(await status.ariaSnapshot()).not.toContain(announcement);
      await button.click();
      await expect(status).toHaveText(announcement);
      expect(await status.ariaSnapshot()).toContain(announcement);
    });
  }

  test("pairing: arrow keys switch the QR and keep focus on the chosen scanner", async ({
    page,
  }) => {
    await openSettings(page, "pairing", "Pairing", LINK_ON, PAIRING_ON);
    const block = page.getByTestId("pairing-qr-block");
    const hylla = block.getByRole("radio", { name: /Scan in Hylla/ });
    const camera = block.getByRole("radio", { name: /Scan with Camera/ });
    await expect(hylla).toBeChecked();
    await hylla.press("ArrowDown");
    await expect(camera).toBeFocused();
    await expect(camera).toBeChecked();
    await expect(block.getByRole("img")).toHaveAccessibleName(
      "Pairing QR code for iPhone or iPad Camera",
    );
    await expect(block.getByTestId("scan-instructions")).toContainText(
      "open Camera",
    );
    await camera.press("ArrowUp");
    await expect(hylla).toBeFocused();
    await expect(hylla).toBeChecked();
    await expect(block.getByRole("img")).toHaveAccessibleName(
      "Pairing QR code for Hylla’s scanner",
    );
  });

  /**
   * KEYBOARD: every stop on the pairing tab is reachable by Tab from the top
   * and draws a focus indicator. Axe reads markup; this is the live browser.
   */
  test("pairing: every Tab stop shows a focus indicator", async ({
    page,
  }, testInfo) => {
    await openSettings(page, "pairing", "Pairing", LINK_ON, PAIRING_BUSY);
    await pressOn(
      page,
      page
        .getByTestId("pairing-more")
        .getByText("More settings", { exact: true }),
    );
    // The phone's request takes focus to its Deny as it arrives. A press on
    // a fold bar takes no focus, so nothing else has moved it: the walk waits
    // for it, or its rest would be read with Deny's ring on.
    await expect(
      page.getByTestId("pairing-request").getByRole("button", { name: "Deny" }),
    ).toBeFocused();
    const stops = await tabStops(page);
    await testInfo.attach("pairing-tab-stops.json", {
      body: JSON.stringify(stops, null, 2),
      contentType: "application/json",
    });
    expect(stops.length, "the pairing tab has no Tab stop").toBeGreaterThan(5);
    const unindicated = stops.filter(
      (s) => !s.focusVisible || !hasVisibleIndicator(s),
    );
    expect(
      unindicated,
      `stops with no visible focus indicator:\n${JSON.stringify(unindicated, null, 2)}`,
    ).toEqual([]);
  });

  /**
   * A save in flight leaves every control that waits on it focusable, so only
   * its look says it cannot act: the address buttons dim as Save and the
   * switch do, in both themes.
   */
  for (const scheme of ["light", "dark"] as const) {
    test(`pairing: controls waiting on a save dim, the address buttons too, in ${scheme}`, async ({
      page,
    }, testInfo) => {
      await page.emulateMedia({ colorScheme: scheme });
      await openSettings(
        page,
        "pairing",
        "Pairing",
        LINK_OFF,
        { state: "off" },
        {
          remote_link_settings_save: { __pending: true },
        },
      );
      const form = page.getByTestId("phone-link-settings");
      await pressOn(page, form.getByText("More settings", { exact: true }));
      const chip = form.getByRole("button", {
        name: "Use Home network address 192.168.1.20:4960",
      });
      const other = form.getByRole("button", {
        name: "Use Tailscale address 100.101.102.103:4960",
      });
      const save = form.getByRole("button", { name: "Save", exact: true });
      const opacity = (l: typeof chip) =>
        l.evaluate((el) => {
          for (const a of el.getAnimations()) a.finish();
          return getComputedStyle(el).opacity;
        });
      expect(await opacity(chip)).toBe("1");
      await chip.click();
      for (const control of [chip, other, save]) {
        await expect(control).toHaveAttribute("aria-disabled", "true");
        expect(await opacity(control)).toBe("0.5");
      }
      await expect(chip).toBeFocused();
      await form.screenshot({
        path: testInfo.outputPath(`pairing-saving-${scheme}.png`),
        animations: "disabled",
      });
    });
  }

  /**
   * A refused address keeps its red edge, and the keyboard landing on it
   * still shows: the ring takes the focus colour.
   */
  test("pairing: a refused address shows its focus ring, unlike its resting look", async ({
    page,
  }, testInfo) => {
    await openSettings(
      page,
      "pairing",
      "Pairing",
      LINK_OFF,
      { state: "off" },
      {
        remote_link_settings_save: {
          __reject: {
            errors: [
              'listen: "0.0.0.0:4960" means every network at once; use this machine\'s own address instead',
            ],
          },
        },
      },
    );
    const form = page.getByTestId("phone-link-settings");
    await pressOn(page, form.getByText("More settings", { exact: true }));
    const field = form.getByLabel("Address", { exact: true });
    await field.fill("0.0.0.0:4960");
    await form.getByRole("button", { name: "Save", exact: true }).click();
    await expect(field).toHaveAttribute("aria-invalid", "true");
    await form.getByRole("button", { name: "Save", exact: true }).focus();
    const resting = await field.evaluate((el) => {
      for (const a of el.getAnimations()) a.finish();
      return getComputedStyle(el).boxShadow;
    });
    await pressTab(page, true);
    // Shift+Tab may land on the list's text box first when it is open; walk
    // back until the address field has focus.
    for (
      let i = 0;
      i < 8 && !(await field.evaluate((el) => el === document.activeElement));
      i++
    ) {
      await pressTab(page, true);
    }
    await expect(field).toBeFocused();
    const focused = await field.evaluate((el) => {
      for (const a of el.getAnimations()) a.finish();
      return getComputedStyle(el).boxShadow;
    });
    expect(focused).not.toBe(resting);
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await form.screenshot({
        path: testInfo.outputPath(
          `pairing-refused-address-focused-${scheme}.png`,
        ),
        animations: "disabled",
      });
    }
  });

  /**
   * The desktop's Allow/Deny prompt, raised in the main window when a phone
   * scans the code. Scoped to the dialog: the chrome behind it is the main
   * window's own spec.
   */
  test("the pair-approval dialog has zero WCAG A/AA and target-size violations", async ({
    page,
  }, testInfo) => {
    await installTauriShellBridge(page, BACKEND, {});
    await answerCommands(page, {
      ...nativeAnswers(LINK_ON, PAIRING_BUSY),
      remote_pair_answered_in: { panel: false, focused: true },
    });
    await page.goto("/", { waitUntil: "load" });
    const dialog = page.getByTestId("pair-approval");
    await expect(dialog).toBeVisible({ timeout: 30_000 });
    // Deny takes focus so Enter never allows, and the ring must be seen on it.
    await expect(page.getByRole("button", { name: "Deny" })).toBeFocused();
    await judgePage(
      page,
      testInfo,
      "pair-approval",
      '[data-testid="pair-approval"]',
    );
  });

  /**
   * POSITIVE CONTROL ON THE REVEAL. Axe judges contrast only on screen, so a
   * scan that never grows the page passes whatever sits below the fold. This
   * plants one unreadable line at the very bottom of the longest tab and
   * watches the SAME verdict miss it unrevealed, catch it revealed, and clear
   * once it is gone. DOM-only, reverted in the page.
   */
  test("the reveal reaches below the fold — a planted grey line goes red, removal goes green", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "instrument control, not a rendering property — runs once",
    );
    await openSettings(page, "general", "General");
    await page.evaluate(() => {
      const line = document.createElement("p");
      line.id = "a11y-fold-control";
      line.textContent = "Planted low-contrast line";
      line.style.cssText = "color:#c8c8c8;background:#ffffff;margin:0";
      document.querySelector('[role="tabpanel"]')?.append(line);
    });
    const planted = (r: { violations: { nodes: { target: unknown[] }[] }[] }) =>
      r.violations
        .flatMap((v) => v.nodes)
        .some((n) => n.target.join(" ").includes("a11y-fold-control"));
    await expect(page.locator("#a11y-fold-control")).not.toBeInViewport();

    const folded = await scanWithTargets(page);
    expect(planted(folded), "axe judged a line it could not see").toBe(false);

    await revealAll(page);
    await expect(page.locator("#a11y-fold-control")).toBeInViewport();
    const revealed = await scanWithTargets(page);
    expect(planted(revealed), "the reveal did not reach the fold").toBe(true);
    expect(() => assertClean(revealed.violations, "planted")).toThrow();

    await page.evaluate(() =>
      document.getElementById("a11y-fold-control")?.remove(),
    );
    const cleared = await scanWithTargets(page);
    assertClean(cleared.violations, "after removing the planted line");
  });

  /**
   * POSITIVE CONTROL ON THE SLICES. A page taller than one pass is judged in
   * slices, so its bottom is judged only by a later one. A spacer makes the
   * General tab that tall, and a grey line under it must be missed by the
   * first pass alone and caught by the sliced scan. DOM-only, in the page.
   */
  test("the sliced scan reaches the bottom of a page taller than one pass", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "instrument control, not a rendering property — runs once",
    );
    await openSettings(page, "general", "General");
    await page.evaluate((tall) => {
      const panel = document.querySelector('[role="tabpanel"]');
      if (panel === null) throw new Error("no tab panel");
      const spacer = document.createElement("div");
      spacer.style.height = `${tall}px`;
      const line = document.createElement("p");
      line.id = "a11y-slice-control";
      line.textContent = "Planted low-contrast line";
      line.style.cssText = "color:#c8c8c8;background:#ffffff;margin:0";
      panel.append(spacer, line);
    }, MAX_PASS * 1.5);
    const planted = (r: { violations: { nodes: { target: unknown[] }[] }[] }) =>
      r.violations
        .flatMap((v) => v.nodes)
        .some((n) => n.target.join(" ").includes("a11y-slice-control"));

    const height = await revealAll(page);
    expect(height).toBeGreaterThan(MAX_PASS);
    await expect(page.locator("#a11y-slice-control")).not.toBeInViewport();
    const firstPass = await scanWithTargets(page);
    expect(planted(firstPass), "one pass judged the page's bottom").toBe(false);

    let slices = 0;
    const sliced = await scanRevealed(page, undefined, async (_, of) => {
      slices = of;
    });
    expect(slices).toBeGreaterThan(1);
    expect(planted(sliced), "the slices did not reach the bottom").toBe(true);
  });

  /**
   * POSITIVE CONTROL ON THE FOCUS CHECK the Tab walks rest on. Three planted
   * buttons, walked by Tab like any other stop: one whose focus draws
   * Tailwind's `ring-0` stack (zero shadows, the false green this check once
   * gave), one that wears the same ring at rest and at focus, and one with a
   * real 3px ring. Only the last may pass.
   *
   * A fourth holds focus as the walk starts and fades its real ring out over
   * two seconds, holding the full ring until the end: its rest must be read
   * once the fade is over, or the ring still fading is taken for its rest and
   * a working indicator reads as absent. DOM-only, in the page.
   */
  test("the focus check fires — a ring-0 or unchanged ring is red, a real ring is green", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "instrument control, not a rendering property — runs once",
    );
    await openSettings(page, "general", "General");
    await page.evaluate(() => {
      const style = document.createElement("style");
      style.textContent = [
        "#a11y-ring-zero:focus-visible{outline:none;box-shadow:0 0 #0000,0 0 0 0 rgb(0 0 0/.3)}",
        "#a11y-ring-same,#a11y-ring-same:focus-visible{outline:none;box-shadow:0 0 0 3px rgb(0 0 0/.5)}",
        "#a11y-ring-real{outline:none}",
        "#a11y-ring-real:focus-visible{box-shadow:0 0 0 3px rgb(0 0 0/.5)}",
        "#a11y-ring-faded{outline:none;transition:box-shadow 2s steps(1,end)}",
        "#a11y-ring-faded:focus{box-shadow:0 0 0 3px rgb(0 0 0/.5)}",
      ].join("\n");
      document.head.append(style);
      const panel = document.querySelector('[role="tabpanel"]');
      for (const id of [
        "a11y-ring-zero",
        "a11y-ring-same",
        "a11y-ring-real",
        "a11y-ring-faded",
      ]) {
        const b = document.createElement("button");
        b.id = id;
        b.type = "button";
        b.textContent = id;
        panel?.prepend(b);
      }
      document.getElementById("a11y-ring-faded")?.focus();
    });
    // Its ring is fully drawn before the walk, so the walk starts from it.
    await expect
      .poll(
        () =>
          page.evaluate(
            () =>
              getComputedStyle(
                document.getElementById("a11y-ring-faded") as HTMLElement,
              ).boxShadow,
          ),
        { timeout: 10_000 },
      )
      .toBe("rgba(0, 0, 0, 0.5) 0px 0px 0px 3px");
    const stops = await tabStops(page);
    const verdict = Object.fromEntries(
      [
        "a11y-ring-zero",
        "a11y-ring-same",
        "a11y-ring-real",
        "a11y-ring-faded",
      ].map((id) => {
        const stop = stops.find((s) => s.name === id);
        return [
          id,
          stop === undefined ? "not reached" : hasVisibleIndicator(stop),
        ];
      }),
    );
    expect(verdict, JSON.stringify(stops, null, 2)).toEqual({
      "a11y-ring-zero": false,
      "a11y-ring-same": false,
      "a11y-ring-real": true,
      "a11y-ring-faded": true,
    });
  });
});
