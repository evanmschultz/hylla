import type { Page } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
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
    // The theme's accent as a count draws it, readable (`readableAccent.ts`),
    // as the stylesheet resolves it right now.
    const probe = document.createElement("span");
    probe.style.background = "var(--count-accent)";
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
    // The theme takes the system's new look on its change event, a render
    // later: read before then and both looks are the first one.
    await expect(page.locator("html")).toHaveClass(
      new RegExp(`(^|\\s)${scheme}(\\s|$)`),
    );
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

/**
 * Every shipped theme, light and dark, as the browser draws it: the count's
 * number reads at WCAG AA (4.5:1) on its fill, and the fill is the theme's
 * own accent wherever that accent already reads so, and elsewhere that
 * accent adjusted just enough.
 */
test("in every shipped theme, light and dark, the count reads at AA on the theme's accent", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.goto(FIRST_SCREEN);
  await expect(
    page.getByRole("button", { name: /^Toggle sidebar/ }),
  ).toBeVisible();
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
      questionId: "e2e-bell-every-theme",
    });
  });
  await expect(page.locator("[data-count-bubble]").first()).toBeVisible();
  const measured = await page.evaluate(async () => {
    const { applyTheme } = (await import(
      "/src/modules/theme/applyTheme.ts" as string
    )) as { applyTheme: (t: unknown, m: "light" | "dark") => void };
    const { listBuiltinThemes } = (await import(
      "/src/modules/theme/themes/index.ts" as string
    )) as {
      listBuiltinThemes: () => {
        id: string;
        variants: Partial<Record<"light" | "dark", { colors?: object }>>;
      }[];
    };
    const rgb = (css: string) =>
      (css.match(/[\d.]+/g) ?? []).slice(0, 3).map(Number);
    const lum = (c: number[]) => {
      const ch = c.map((v) => {
        const s = v / 255;
        return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2];
    };
    const ratio = (a: string, b: string) => {
      const [hi, lo] = [lum(rgb(a)), lum(rgb(b))].sort((x, y) => y - x);
      return (hi + 0.05) / (lo + 0.05);
    };
    const bubble = document.querySelector<HTMLElement>("[data-count-bubble]");
    if (bubble === null) return null;
    const probe = document.createElement("span");
    probe.style.background = "var(--primary)";
    document.body.append(probe);
    const out: {
      id: string;
      ratio: number;
      own: number;
      sameAsAccent: boolean;
    }[] = [];
    for (const theme of listBuiltinThemes()) {
      for (const mode of ["light", "dark"] as const) {
        if (!theme.variants[mode]?.colors) continue;
        document.documentElement.classList.toggle("dark", mode === "dark");
        applyTheme(theme, mode);
        const s = getComputedStyle(bubble);
        const accent = getComputedStyle(probe).backgroundColor;
        out.push({
          id: `${theme.id} ${mode}`,
          ratio: ratio(s.color, s.backgroundColor),
          own: ratio(s.color, accent),
          sameAsAccent: s.backgroundColor === accent,
        });
      }
    }
    probe.remove();
    return out;
  });
  expect(measured).not.toBeNull();
  const rows = measured ?? [];
  expect(
    rows.length,
    "every shipped theme with colours",
  ).toBeGreaterThanOrEqual(20);
  const failures = rows.flatMap((r) => [
    ...(r.ratio < 4.5 ? [`${r.id}: ${r.ratio.toFixed(2)}:1`] : []),
    // Its own accent where that already reads: no change made for nothing.
    ...(r.own >= 4.5 && !r.sameAsAccent ? [`${r.id}: accent changed`] : []),
    // Changed only just enough: never far past AA.
    ...(r.own < 4.5 && r.ratio > 4.7
      ? [`${r.id}: adjusted to ${r.ratio.toFixed(2)}:1`]
      : []),
  ]);
  await page.screenshot({
    path: info.outputPath(`bell-every-theme-${info.project.name}.png`),
    clip: { x: 1280 - 200, y: 0, width: 200, height: 60 },
  });
  expect(failures, JSON.stringify(rows, null, 1)).toEqual([]);
  expect(
    rows.filter((r) => !r.sameAsAccent).map((r) => r.id),
    "the themes adjusted",
  ).toHaveLength(7);
  expect(errors, errors.join("\n")).toHaveLength(0);
});
