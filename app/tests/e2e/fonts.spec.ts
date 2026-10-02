import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
  seededStoreWrites,
} from "./tauri-shell-bridge";

/**
 * THE FONT RULE, as the running app draws it: the General font settings size
 * and face every area — interface, terminal, editor — and an area's own
 * settings count only while its override switch is on.
 *
 * Read off what renders: computed styles of the real header, the real xterm
 * (DOM renderer, so its rows carry the size) and the editor's real extension
 * set. Settings change through the same setters and change event the settings
 * window uses, so a window that missed the event would stay at the old size.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

function desktopOnly(info: TestInfo): void {
  test.skip(
    info.project.name !== "desktop-1280x800",
    "the rule is one per build, not per viewport; the desktop project runs it",
  );
}

/** Hands an emitted event to this window's own listeners, as Tauri does. */
async function relayEvents(page: Page): Promise<void> {
  await page.addInitScript(() => {
    type Args = Record<string, unknown>;
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (c: string, a: Args) => unknown;
        runCallback: (id: number, data: unknown) => void;
      };
    };
    const listeners = new Map<string, number[]>();
    let next = 1;
    const inner = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
      if (cmd === "plugin:event|listen") {
        const event = String(args.event);
        listeners.set(event, [
          ...(listeners.get(event) ?? []),
          args.handler as number,
        ]);
        return Promise.resolve(next++);
      }
      if (cmd === "plugin:event|emit") {
        const event = String(args.event);
        for (const handler of listeners.get(event) ?? []) {
          w.__TAURI_INTERNALS__.runCallback(handler, {
            event,
            id: 0,
            payload: args.payload,
          });
        }
        return Promise.resolve(null);
      }
      return inner(cmd, args);
    };
  });
}

/**
 * The main window with a terminal open and the editor's own extensions
 * mounted beside it. The editor needs a workspace to open a file, which this
 * tier has none of, so its real extension set is mounted in the real page,
 * under the real root the app writes the font variables on.
 */
async function openApp(
  page: Page,
  entries: ReadonlyArray<readonly [string, unknown]>,
): Promise<void> {
  // DOM renderer: its rows carry the size xterm draws at, where WebGL's canvas
  // carries none a style can read.
  await installTauriShellBridge(
    page,
    BACKEND,
    {},
    {
      store: "settings",
      entries: [["terminalWebglEnabled", false], ...entries],
    },
  );
  await relayEvents(page);
  await page.goto("/", { waitUntil: "load" });
  await expect(page.locator("[data-room]")).toBeVisible({ timeout: 30_000 });
  await page.getByText("shell", { exact: true }).click();
  await expect(page.locator(".xterm-rows")).toHaveCount(1, { timeout: 30_000 });
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountEditorProbe } from "/tests/e2e/mount/editorProbe.tsx"; mountEditorProbe();',
  });
  await expect(
    page.getByTestId("font-probe-editor").locator(".cm-scroller"),
  ).toBeVisible();
}

type Drawn = {
  /** The root size every rem text size is read against. */
  root: number;
  /** A Tailwind spacing utility, which the font size must leave alone. */
  pad: number;
  ui: number;
  uiFamily: string;
  terminal: number;
  terminalFamily: string;
  editor: number;
  editorFamily: string;
};

async function drawn(page: Page): Promise<Drawn> {
  return page.evaluate(() => {
    const style = (el: Element | null) => {
      if (el === null) throw new Error("font probe: element missing");
      return getComputedStyle(el);
    };
    // The header's own tab label: interface text drawn by a Tailwind class.
    const tab = [...document.querySelectorAll("[data-room] *")].find(
      (el) => el.childElementCount === 0 && el.textContent?.trim() === "shell",
    );
    const ui = style(tab ?? null);
    const rows = style(document.querySelector(".xterm-rows"));
    const editor = style(
      document.querySelector('[data-testid="font-probe-editor"] .cm-scroller'),
    );
    return {
      root: Number.parseFloat(style(document.documentElement).fontSize),
      pad: Number.parseFloat(
        style(document.querySelector(".px-2")).paddingLeft,
      ),
      ui: Number.parseFloat(ui.fontSize),
      uiFamily: ui.fontFamily,
      terminal: Number.parseFloat(rows.fontSize),
      terminalFamily: rows.fontFamily,
      editor: Number.parseFloat(editor.fontSize),
      editorFamily: editor.fontFamily,
    };
  });
}

/** One setter from the settings store, run as the settings window runs it. */
async function set(page: Page, setter: string, value: unknown): Promise<void> {
  await page.evaluate(
    async ([name, v]) => {
      const store = (await import(
        "/src/modules/settings/store.ts" as string
      )) as Record<string, (x: unknown) => Promise<void>>;
      await store[name as string](v);
    },
    [setter, value] as const,
  );
}

test("the General size and faces reach the interface, the terminal and the editor", async ({
  page,
}, info) => {
  desktopOnly(info);
  const errors = collectBrowserErrors(page);
  await openApp(page, [["fontSettingsVersion", 1]]);

  const before = await drawn(page);
  // The design size draws each area as it always has.
  expect(before.root).toBe(16);
  expect(before.pad).toBe(8);
  expect(before.terminal).toBe(14);
  expect(before.editor).toBe(13);
  await page.screenshot({ path: info.outputPath("app-font-14.png") });

  await set(page, "setFontSize", 18);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(18);
  // The tab animates its properties, so its text is read once it settles.
  await expect
    .poll(async () => (await drawn(page)).ui)
    .toBeCloseTo((before.ui * 18) / 14, 1);
  const bigger = await drawn(page);
  expect(bigger.root).toBeCloseTo((16 * 18) / 14, 1);
  expect(bigger.editor).toBeCloseTo((13 * 18) / 14, 1);
  // Text only: spacing keeps its px, since zoom is what scales layout.
  expect(bigger.pad).toBe(8);
  await page.screenshot({ path: info.outputPath("app-font-18.png") });

  await set(page, "setUiFontFamily", "Georgia");
  await set(page, "setCodeFontFamily", "Courier New");
  await expect
    .poll(async () => (await drawn(page)).uiFamily)
    .toMatch(/^"?Georgia"?,/);
  const faces = await drawn(page);
  expect(faces.terminalFamily).toMatch(/^"?Courier New"?,/);
  expect(faces.editorFamily).toMatch(/^"?Courier New"?,/);
  // A face is not a size: nothing moved.
  expect(faces.terminal).toBe(18);
  expect(faces.ui).toBeCloseTo(bigger.ui, 1);

  // Saved where the next launch reads it.
  expect(await seededStoreWrites(page)).toEqual(
    expect.arrayContaining([
      { key: "fontSize", value: 18 },
      { key: "uiFontFamily", value: "Georgia" },
      { key: "codeFontFamily", value: "Courier New" },
    ]),
  );
  expect(errors).toEqual([]);
});

test("an area's own font wins only while its override switch is on", async ({
  page,
}, info) => {
  desktopOnly(info);
  await openApp(page, [["fontSettingsVersion", 1]]);
  const base = await drawn(page);

  // Set, but switched off: nothing may draw from them.
  await set(page, "setTerminalFontSize", 11);
  await set(page, "setTerminalFontFamily", "Courier New");
  await set(page, "setEditorFontSize", 20);
  await set(page, "setFontSize", 16);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(16);
  let now = await drawn(page);
  expect(now.terminalFamily).not.toMatch(/Courier New/);
  expect(now.editor).toBeCloseTo((13 * 16) / 14, 1);

  await set(page, "setTerminalFontOverride", true);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(11);
  expect((await drawn(page)).terminalFamily).toMatch(/^"?Courier New"?,/);
  await set(page, "setEditorFontOverride", true);
  await expect.poll(async () => (await drawn(page)).editor).toBe(20);

  // General still moves the rest of the app, and only the rest.
  await set(page, "setFontSize", 20);
  await expect
    .poll(async () => (await drawn(page)).ui)
    .toBeCloseTo((base.ui * 20) / 14, 1);
  now = await drawn(page);
  expect(now.terminal).toBe(11);
  expect(now.editor).toBe(20);

  // Off again: General takes both back.
  await set(page, "setTerminalFontOverride", false);
  await set(page, "setEditorFontOverride", false);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(20);
  expect((await drawn(page)).editor).toBeCloseTo((13 * 20) / 14, 1);
});

test("an upgrade keeps a saved terminal size by switching its override on", async ({
  page,
}, info) => {
  desktopOnly(info);
  // Saved by a build that had no General font: no version key.
  await openApp(page, [
    ["terminalFontSize", 17],
    ["editorFontSize", 15],
  ]);
  const now = await drawn(page);
  expect(now.terminal).toBe(17);
  expect(now.editor).toBe(15);
  expect(await seededStoreWrites(page)).toEqual(
    expect.arrayContaining([
      { key: "terminalFontOverride", value: true },
      { key: "editorFontOverride", value: true },
      { key: "fontSettingsVersion", value: 1 },
    ]),
  );
});

test.describe("the Fonts settings", () => {
  async function openGeneral(page: Page): Promise<void> {
    await installTauriShellBridge(page, BACKEND, SHIPPED_DEFAULTS_ROUTES, {
      store: "settings",
      entries: [["fontSettingsVersion", 1]],
    });
    await relayEvents(page);
    await page.goto("/settings.html?tab=general", { waitUntil: "load" });
    await expect(page.getByTestId("font-size")).toBeVisible({
      timeout: 30_000,
    });
  }

  const titleSize = (page: Page) =>
    page
      .getByText("Interface font", { exact: true })
      .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize));

  test("say what each setting controls, and the size moves the settings' own text", async ({
    page,
  }, info) => {
    desktopOnly(info);
    await openGeneral(page);
    for (const name of [
      "Font size",
      "Interface font",
      "Code font",
      "Own font for the terminal",
    ]) {
      await expect(page.getByText(name, { exact: true })).toBeVisible();
    }
    // The terminal's own settings are hidden while they count for nothing.
    await expect(page.getByTestId("terminal-font-size")).toHaveCount(0);

    const at14 = await titleSize(page);
    await page.getByText("Font size", { exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("settings-fonts-14.png") });

    await page.getByTestId("font-size").click();
    await page.getByRole("option", { name: "18 px" }).click();
    await expect(page.getByTestId("font-size")).toHaveText(/18 px/);
    await expect.poll(() => titleSize(page)).toBeCloseTo((at14 * 18) / 14, 1);
    expect(await seededStoreWrites(page)).toContainEqual({
      key: "fontSize",
      value: 18,
    });
    await page.getByText("Font size", { exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("settings-fonts-18.png") });

    // The switch is reachable and operable from the keyboard.
    const override = page.getByRole("switch", {
      name: "Own font for the terminal",
    });
    await override.focus();
    await page.keyboard.press("Space");
    await expect(override).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("terminal-font-size")).toBeVisible();
    await expect(page.getByTestId("terminal-font-family")).toBeVisible();
    await override.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: info.outputPath("settings-terminal-override.png"),
    });
  });

  test("the Fonts rows pass axe in both themes, at both sizes", async ({
    page,
  }, info) => {
    desktopOnly(info);
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await openGeneral(page);
      for (const size of ["14 px", "20 px"]) {
        await page.getByTestId("font-size").click();
        await page.getByRole("option", { name: size }).click();
        await expect(page.getByTestId("font-size")).toHaveText(size);
        const { violations } = await new AxeBuilder({ page })
          .include('[data-testid="font-size"]')
          .include('[data-testid="ui-font-family"]')
          .include('[data-testid="code-font-family"]')
          .include('[data-testid="terminal-font-override"]')
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
          .analyze();
        expect(
          violations.map((v) => `${v.id}: ${v.nodes.length}`),
          `${scheme} ${size}`,
        ).toEqual([]);
      }
    }
  });
});
