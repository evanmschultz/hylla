import type { Page, TestInfo } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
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

/**
 * Hands an emitted event to every window's listeners, as Tauri does: this
 * page's own, and every other page of the same browser context, which stand
 * in for the app's other windows.
 */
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
    const deliver = (event: string, payload: unknown) => {
      for (const handler of listeners.get(event) ?? []) {
        w.__TAURI_INTERNALS__.runCallback(handler, { event, id: 0, payload });
      }
    };
    const windows = new BroadcastChannel("hylla-e2e-tauri-events");
    windows.onmessage = (
      m: MessageEvent<{ event: string; payload: unknown }>,
    ) => deliver(m.data.event, m.data.payload);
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
        deliver(event, args.payload);
        windows.postMessage({ event, payload: args.payload });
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
  /** A Tailwind spacing utility, which grows with the font size (DL-550). */
  pad: number;
  ui: number;
  uiFamily: string;
  /** The terminal's tab label: the terminal's chrome (DL-599). */
  tab: number;
  terminal: number;
  terminalFamily: string;
  terminalWeight: string;
  /** The face the terminal's own chrome reads. */
  terminalChromeFamily: string;
  editor: number;
  editorFamily: string;
  editorWeight: string;
};

async function drawn(page: Page): Promise<Drawn> {
  return page.evaluate(() => {
    const style = (el: Element | null) => {
      if (el === null) throw new Error("font probe: element missing");
      return getComputedStyle(el);
    };
    const leaves = [...document.querySelectorAll("[data-room] *")].filter(
      (el) =>
        el.childElementCount === 0 &&
        el.getClientRects().length > 0 &&
        (el.textContent?.trim() ?? "") !== "",
    );
    // The header's own text outside any tab: the window's, drawn by a
    // Tailwind class. A terminal's tab is the terminal's (DL-599).
    const ui = style(
      leaves.find(
        (el) =>
          el.closest("[data-font-surface]") === null &&
          el.closest("[data-tab-id]") === null,
      ) ?? null,
    );
    // The terminal's tab label, drawn from the terminal's own size.
    const tab = style(
      leaves.find((el) => el.textContent?.trim() === "shell") ?? null,
    );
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
      tab: Number.parseFloat(tab.fontSize),
      terminal: Number.parseFloat(rows.fontSize),
      terminalFamily: rows.fontFamily,
      // xterm puts the weight on each run of text, not on its rows.
      terminalWeight: style(
        document.querySelector(".xterm-rows span:not(.xterm-bold)"),
      ).fontWeight,
      terminalChromeFamily: style(document.documentElement)
        .getPropertyValue("--terminal-font-family")
        .trim(),
      editor: Number.parseFloat(editor.fontSize),
      editorFamily: editor.fontFamily,
      editorWeight: editor.fontWeight,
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
  // The shipped size, 12 (DL-592), is the app text's design size: the root is
  // the browser's own, and the terminal and editor draw that same 12 (DL-589).
  expect(before.root).toBe(16);
  expect(before.pad).toBe(8);
  expect(before.terminal).toBe(12);
  expect(before.editor).toBe(12);
  await page.screenshot({ path: info.outputPath("app-font-12.png") });

  await set(page, "setFontSize", 18);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(18);
  // The tab animates its properties, so its text is read once it settles.
  await expect
    .poll(async () => (await drawn(page)).ui)
    .toBeCloseTo((before.ui * 18) / 12, 1);
  const bigger = await drawn(page);
  expect(bigger.root).toBeCloseTo((16 * 18) / 12, 1);
  expect(bigger.editor).toBe(18);
  // Spacing is rem as well, so the layout grows with the text it holds.
  expect(bigger.pad).toBeCloseTo((8 * 18) / 12, 1);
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
  expect(now.editor).toBe(16);

  await set(page, "setTerminalFontOverride", true);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(11);
  expect((await drawn(page)).terminalFamily).toMatch(/^"?Courier New"?,/);
  await set(page, "setEditorFontOverride", true);
  await expect.poll(async () => (await drawn(page)).editor).toBe(20);

  // The tab strip is shared chrome: the terminal's tab keeps the window's
  // size, not its own.
  await expect.poll(async () => (await drawn(page)).tab).toBe(16);

  // General still moves the rest of the app, the tabs included, and only
  // the rest.
  await set(page, "setFontSize", 20);
  await expect
    .poll(async () => (await drawn(page)).ui)
    .toBeCloseTo((base.ui * 20) / 12, 1);
  // A tab eases its text's size in: read once it has.
  await expect.poll(async () => (await drawn(page)).tab).toBe(20);
  now = await drawn(page);
  expect(now.terminal).toBe(11);
  expect(now.editor).toBe(20);

  // Off again: General takes both back.
  await set(page, "setTerminalFontOverride", false);
  await set(page, "setEditorFontOverride", false);
  await expect.poll(async () => (await drawn(page)).terminal).toBe(20);
  await expect.poll(async () => (await drawn(page)).tab).toBe(20);
  expect((await drawn(page)).editor).toBe(20);
});

test("the settings window's own switch and controls move the main window's terminal, at once", async ({
  page,
  context,
}, info) => {
  desktopOnly(info);
  // The developer's saved state: the upgrade left the terminal's own font on.
  const saved: ReadonlyArray<readonly [string, unknown]> = [
    ["fontSettingsVersion", 1],
    ["fontSize", 12],
    ["terminalFontOverride", true],
    ["terminalFontSize", 12],
    ["terminalFontFamily", "Courier New"],
    ["terminalFontWeight", "normal"],
    ["codeFontFamily", "Menlo"],
  ];
  await openApp(page, saved);
  expect((await drawn(page)).terminal).toBe(12);
  expect((await drawn(page)).terminalChromeFamily).toMatch(/^"Courier New",/);

  // The settings window: its own page, its own store, the same events.
  const settings = await context.newPage();
  await installTauriShellBridge(settings, BACKEND, SHIPPED_DEFAULTS_ROUTES, {
    store: "settings",
    entries: [["terminalWebglEnabled", false], ...saved],
  });
  await relayEvents(settings);
  // The terminal's own font sits in Terminal; the global ones in General.
  await settings.goto("/settings.html?tab=terminals", { waitUntil: "load" });
  const own = settings.getByRole("switch", {
    name: "Own font for the terminal",
  });
  await expect(own).toHaveAttribute("aria-checked", "true");
  await own.click();
  await expect(own).toHaveAttribute("aria-checked", "false");
  // Off, at the same General size: the face follows General at once.
  await expect
    .poll(async () => (await drawn(page)).terminalFamily)
    .toMatch(/^"?Menlo"?,/);
  expect((await drawn(page)).terminalChromeFamily).toMatch(/^"Menlo",/);

  await settings.getByRole("tab", { name: "General" }).click();
  await settings.getByTestId("font-size").click();
  await settings.getByRole("option", { name: "18 px" }).click();
  await expect.poll(async () => (await drawn(page)).terminal).toBe(18);

  await settings.getByRole("combobox", { name: "Font weight" }).click();
  await settings.getByRole("option", { name: "Light", exact: true }).click();
  await expect.poll(async () => (await drawn(page)).terminalWeight).toBe("300");
  expect((await drawn(page)).editorWeight).toBe("300");
  await page.screenshot({ path: info.outputPath("main-after-settings.png") });
  await settings.screenshot({ path: info.outputPath("settings-window.png") });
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
      "Font weight",
      "Bold step",
    ]) {
      await expect(page.getByText(name, { exact: true })).toBeVisible();
    }
    // General holds the global fonts only: the terminal's are in Terminal.
    await expect(page.getByTestId("terminal-font-override")).toHaveCount(0);

    // The circled i: a hover shows its note, and so does the keyboard.
    const info_ = page.getByRole("button", { name: "About fonts" });
    await info_.hover();
    const note = page.getByRole("dialog");
    await expect(note).toHaveText(/same font and size/);
    await page.screenshot({ path: info.outputPath("settings-fonts-info.png") });
    await page.mouse.move(0, 0);
    await expect(note).toHaveCount(0);
    await info_.focus();
    await page.keyboard.press("Enter");
    await expect(note).toHaveText(/in its own settings/);
    await page.keyboard.press("Escape");
    await expect(note).toHaveCount(0);
    await expect(info_).toBeFocused();

    // The shipped size (DL-592).
    await expect(page.getByTestId("font-size")).toHaveText(/12 px/);
    const at12 = await titleSize(page);
    await page.getByText("Font size", { exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("settings-fonts-12.png") });

    await page.getByTestId("font-size").click();
    await page.getByRole("option", { name: "18 px" }).click();
    await expect(page.getByTestId("font-size")).toHaveText(/18 px/);
    await expect.poll(() => titleSize(page)).toBeCloseTo((at12 * 18) / 12, 1);
    expect(await seededStoreWrites(page)).toContainEqual({
      key: "fontSize",
      value: 18,
    });
    await page.getByText("Font size", { exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("settings-fonts-18.png") });

    // The terminal's switch, in its own tab, is reachable and operable from
    // the keyboard.
    await page.getByRole("tab", { name: "Terminal" }).click();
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
          .include('[data-testid="bold-step"]')
          .include('[data-slot="info-tip"]')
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
