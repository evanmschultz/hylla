import type { Locator, Page } from "@playwright/test";
import { answerCommands, BACKEND, transitionsDone } from "./a11y-ipc";
import {
  focusState,
  hasVisibleIndicator,
  judgePage,
  snapshotRest,
} from "./a11y-scan";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";

/**
 * Focus rendering only. The real app mounts against the live backend; the
 * external shell bridge delivers native events and holds the layout IPC.
 * A native update and a persistence failure have their own proof in the
 * real-app suite.
 */
test.use({ headless: true });
test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "desktop update controls; phone builds do not own these windows",
);

async function openApp(page: Page): Promise<void> {
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await answerCommands(page, {
    // Keep the real update notice on screen without letting an update quit.
    hylla_ui_layout_set: { __pending: true },
  });
  // Same event transport as zoom.spec.ts: only the shell boundary is replaced.
  await page.addInitScript(() => {
    type Args = Record<string, unknown>;
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args: Args) => unknown;
        runCallback: (id: number, data: unknown) => void;
      };
    };
    const listeners = new Map<number, { event: string; handler: number }>();
    let next = 1;
    const inner = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
      if (cmd === "plugin:event|listen") {
        const id = next++;
        listeners.set(id, {
          event: String(args.event),
          handler: args.handler as number,
        });
        return Promise.resolve(id);
      }
      if (cmd === "plugin:event|unlisten") {
        listeners.delete(args.eventId as number);
        return Promise.resolve(null);
      }
      if (cmd === "plugin:event|emit") {
        const event = String(args.event);
        const targets = [...listeners.entries()].filter(
          ([, listener]) => listener.event === event,
        );
        if (targets.length === 0) throw new Error(`No listener for ${event}`);
        for (const [id, { handler }] of targets) {
          w.__TAURI_INTERNALS__.runCallback(handler, {
            event,
            id,
            payload: args.payload,
          });
        }
        return Promise.resolve(null);
      }
      return inner(cmd, args);
    };
  });
  await page.goto("/?artifact_id=hylla-fixture/e2e-seed&branch=main");
  await expect(page.locator("html")).toHaveAttribute(
    "data-quit-guard",
    "armed",
  );
  await expect(
    page.getByLabel("Workspace panels", { exact: true }),
  ).toBeVisible();
}

async function emit(page: Page, event: string, payload: string): Promise<void> {
  await page.evaluate(
    async ({ event, payload }) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (
            cmd: string,
            args: Record<string, unknown>,
          ) => Promise<unknown>;
        };
      };
      await w.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
        event,
        payload,
      });
    },
    { event, payload },
  );
}

async function tabTo(page: Page, button: Locator): Promise<void> {
  await expect(button).toBeVisible();
  // A surface may autofocus a control. Measure rest with no control focused, then
  // require a fresh trusted Tab landing, not programmatic focus on the target.
  await page.evaluate(() => (document.activeElement as HTMLElement)?.blur());
  await snapshotRest(page);
  const candidates = await page.locator("button,input,a,[tabindex]").count();
  for (let i = 0; i <= candidates; i++) {
    await pressTab(page);
    if (await button.evaluate((el) => el === document.activeElement)) return;
  }
  throw new Error("Tab did not reach the requested action");
}

for (const scheme of ["light", "dark"] as const) {
  test(`Update Not now shows a keyboard ring in ${scheme}`, async ({
    page,
  }, info) => {
    await page.emulateMedia({ colorScheme: scheme });
    await openApp(page);
    await emit(page, "hylla:updating", "accessibility focus check");
    const region = page.getByTestId("updating-notice");
    const shot = "update-not-now";
    const button = region.getByRole("button", { name: "Not now", exact: true });
    await tabTo(page, button);
    await expect(button).toBeFocused();
    await expect(button).toHaveAccessibleName("Not now");
    expect(await page.evaluate(() => document.hasFocus())).toBe(true);
    await transitionsDone(page);
    const state = await focusState(page);
    await info.attach(`${shot}-${scheme}-focus.json`, {
      body: JSON.stringify(state, null, 2),
      contentType: "application/json",
    });
    await page.screenshot({
      path: info.outputPath(`${shot}-${scheme}-focus.png`),
    });
    expect(state).not.toBeNull();
    expect(state?.focusVisible, JSON.stringify(state)).toBe(true);
    expect(
      state !== null && hasVisibleIndicator(state),
      JSON.stringify(state),
    ).toBe(true);
    await judgePage(
      page,
      info,
      `${shot}-${scheme}`,
      '[data-testid="updating-notice"]',
    );
    await page.keyboard.press("Enter");
    await expect(region).not.toBeVisible();
  });
}
