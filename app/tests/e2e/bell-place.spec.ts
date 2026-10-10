import { expect, type Page, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";

/**
 * THE BELL IS FOR GLOBAL THINGS (DL-604): on the desktop it sits at the top
 * row's right end, beside the settings gear, never in a sidebar, and its
 * count is drawn in the theme's accent, following the theme. Judged in the
 * light and the dark look, against the live devserver.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "the desktop's top row: the 1280x800 projects run it",
);

/** The bell and the gear, where they are drawn, and the count's colours. */
function placed(page: Page) {
  return page.evaluate(() => {
    const bell = document.querySelector<HTMLElement>(
      'button[title="Agent notifications"]',
    );
    const gear = document.querySelector<HTMLElement>(
      'button[title="Settings"]',
    );
    if (bell === null || gear === null) return null;
    const b = bell.getBoundingClientRect();
    const g = gear.getBoundingClientRect();
    const bubble = bell.querySelector<HTMLElement>("[data-count-bubble]");
    // The theme's accent, as the stylesheet resolves it right now.
    const probe = document.createElement("span");
    probe.style.background = "var(--primary)";
    probe.style.color = "var(--primary-foreground)";
    document.body.append(probe);
    const accent = getComputedStyle(probe);
    const theme = { fill: accent.backgroundColor, number: accent.color };
    probe.remove();
    return {
      inSidebar: bell.closest("aside") !== null,
      nextIsGear: bell.nextElementSibling === gear,
      gap: Math.round(g.left - b.right),
      sameRow: Math.abs(b.top + b.height / 2 - (g.top + g.height / 2)) < 2,
      atRightEnd: window.innerWidth - g.right < 48,
      bubble:
        bubble === null
          ? null
          : {
              fill: getComputedStyle(bubble).backgroundColor,
              number: getComputedStyle(bubble).color,
            },
      theme,
    };
  });
}

test("the bell sits beside the gear, and its count draws the theme's accent in the light and the dark look", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.goto(FIRST_SCREEN);
  await expect(
    page.getByRole("button", { name: /^Toggle sidebar/ }),
  ).toBeVisible();

  // Something for the bell to count, handed to the bell's own store as a
  // notice sends it: the browser build has no OS notices to carry one, and
  // the real app's tier (`tests/real-app/board.test.ts`) proves the delivery.
  await page.evaluate(async () => {
    const { useAgentStore } = (await import(
      "/src/modules/agents/store/agentStore.ts" as string
    )) as {
      useAgentStore: {
        getState: () => { pushNotification: (n: unknown) => void };
      };
    };
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "e2e-orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Count me?",
      questionId: "e2e-bell-question",
    });
  });

  const fills: string[] = [];
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const at = await expect
      .poll(async () => (await placed(page))?.bubble ?? null, {
        message: `the bell's count, ${scheme}`,
        timeout: 30_000,
      })
      .not.toBeNull()
      .then(() => placed(page));
    expect(at).not.toBeNull();
    if (at === null) return;
    expect(at.inSidebar, "never in a sidebar").toBe(false);
    expect(at.nextIsGear, "the gear comes right after it").toBe(true);
    expect(at.sameRow, "on the gear's row").toBe(true);
    expect(at.gap).toBeLessThanOrEqual(12);
    expect(at.atRightEnd, "at the row's right end").toBe(true);
    expect(at.bubble, `${scheme}: the count in the theme's accent`).toEqual(
      at.theme,
    );
    fills.push(at.theme.fill);
    await page.screenshot({
      path: info.outputPath(`bell-${scheme}-${info.project.name}.png`),
      clip: { x: 1280 - 200, y: 0, width: 200, height: 60 },
    });
  }
  // The two looks draw two different accents: the count followed the theme.
  expect(new Set(fills).size, fills.join(" vs ")).toBe(2);
  expect(errors, errors.join("\n")).toHaveLength(0);
});
