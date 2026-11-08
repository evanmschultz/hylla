import type { Page } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import { noticesUndeclared } from "./tauri-shell-bridge";

/**
 * Settings > Board > "Search by meaning" against the LIVE
 * devserver: the rows show the `board.search` row settings.db declares, the
 * model list is the declared models, and a value the desktop refuses is said
 * as an alert with nothing written.
 *
 * The settings window is a Tauri webview, so the IPC mock bridges the
 * commands these rows call to the devserver's routes, failing the way each
 * command fails. The Tauri commands themselves are proven in `src-tauri`'s
 * own suite (HYLLA.md §9).
 *
 * ISOLATION: settings.db is shared across parallel specs and this row has one
 * value, so only one project writes, and only values the desktop refuses.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

async function installTauriMock(page: Page): Promise<void> {
  const notices = noticesUndeclared();
  await page.addInitScript(
    ({ backend, notices }) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__?: Record<string, unknown>;
        __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
      };
      w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
        w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
      w.__TAURI_INTERNALS__.metadata = {
        currentWindow: { label: "settings" },
        currentWebview: { windowLabel: "settings", label: "settings" },
      };
      const base = `http://${backend}`;
      const get = async (path: string) => {
        const res = await fetch(`${base}${path}`);
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        return res.json();
      };
      const callbacks = new Map<number, (data: unknown) => unknown>();
      w.__TAURI_INTERNALS__.invoke = async (
        cmd: string,
        payload?: Record<string, unknown>,
      ) => {
        switch (cmd) {
          case "hylla_board_delivery_settings_get":
            return (await get("/board_delivery_settings")).settings;
          case "hylla_board_columns":
            return get("/board_columns");
          case "hylla_board_search_settings_get":
            return (await get("/board_search_settings")).settings;
          case "hylla_board_search_settings_set": {
            const res = await fetch(`${base}/board_search_settings`, {
              method: "POST",
              headers: { "content-type": "application/json" },
              body: JSON.stringify(payload?.settings),
            });
            // The command's refusal crosses the IPC boundary as the same
            // object the devserver answers: its words, kind and field.
            if (!res.ok) {
              const text = await res.text();
              let refusal: unknown;
              try {
                refusal = JSON.parse(text);
              } catch {
                throw text;
              }
              throw refusal;
            }
            return res.json();
          }
          case "hylla_model_settings_list":
            return get("/model_settings");
          case "hylla_attachment_limits_get":
            return (await get("/attachment_limits")).limits;
          // The settings store loads on mount.
          case "hylla_app_store_entries":
          case "pty_list_shells":
          case "wsl_list_distros":
            return [];
          case "hylla_notices_get":
            return notices;
          // The bell reads the notices the desktop keeps; none kept here.
          case "hylla_bell_list":
            return [];
          default:
            return null;
        }
      };
      w.__TAURI_INTERNALS__.transformCallback = (
        cb?: (data: unknown) => unknown,
        once = false,
      ) => {
        const id = Math.floor(Math.random() * 2 ** 31);
        callbacks.set(id, (data: unknown) => {
          if (once) callbacks.delete(id);
          return cb?.(data);
        });
        return id;
      };
      w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
        callbacks.delete(id);
      w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
        callbacks.get(id)?.(data);
      w.__TAURI_INTERNALS__.callbacks = callbacks;
      w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
    },
    { backend: BACKEND, notices },
  );
}

async function declared(page: Page): Promise<unknown> {
  const res = await page.request.get(`http://${BACKEND}/board_search_settings`);
  expect(res.ok(), await res.text()).toBe(true);
  return ((await res.json()) as { settings: unknown }).settings;
}

/** The one project that asks the shared row to change; the others only read. */
const WRITER = "desktop-1280x800";

async function open(page: Page) {
  await installTauriMock(page);
  await page.goto("/settings.html?tab=board");
  const rows = page.getByTestId("board-search-setting");
  await expect(rows).toBeVisible({ timeout: 30_000 });
  const meaning = rows.getByRole("switch", { name: "Search by meaning" });
  await expect(meaning).toBeEnabled();
  return { rows, meaning };
}

test.describe("Settings > Board delivery (live devserver)", () => {
  test("shows declared exclusions with named keyboard controls", async ({
    page,
  }, testInfo) => {
    await installTauriMock(page);
    await page.goto("/settings.html?tab=board");
    const row = page.getByTestId("board-delivery");
    const archived = row.getByRole("checkbox", {
      name: "Archived",
      exact: true,
    });
    await expect(archived).toBeEnabled();
    await expect(archived).toBeChecked();
    await archived.focus();
    await archived.press("Space");
    await expect(archived).not.toBeChecked();
    await archived.press("Space");
    await expect(archived).toBeChecked();
    await expect(
      row.getByRole("button", { name: "Save delivery" }),
    ).toBeEnabled();
    await row.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`board-delivery-${testInfo.project.name}.png`),
      animations: "disabled",
    });
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="board-delivery"]')
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations)).toEqual([]);
  });
});

test.describe("Settings > Search by meaning (live devserver, 3 viewports)", () => {
  test("shows the declared row, readable and reachable", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    const { rows, meaning } = await open(page);
    // The shipped row is off; a writer project only ever asks for values
    // the desktop refuses, so it stays off.
    await expect(meaning).toHaveAttribute("aria-checked", "false");
    await expect(
      rows.getByRole("combobox", { name: "Meaning model" }),
    ).toBeVisible();
    await expect(
      rows.getByRole("textbox", { name: "Closeness needed" }),
    ).toBeVisible();
    await rows.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(
        `board-search-setting-${testInfo.project.name}.png`,
      ),
      animations: "disabled",
    });
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="board-search-setting"]')
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 1)).toEqual([]);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("says each refusal as an alert, and writes nothing", async ({
    page,
    browserErrors,
  }, testInfo) => {
    browserErrors.expect(
      /^Failed to load resource: the server responded with a status of 400 \(Bad Request\)$/,
    );
    test.skip(
      testInfo.project.name !== WRITER,
      "settings.db is shared; one project asks it to change",
    );
    const consoleErrors = collectBrowserErrors(page);
    const before = await declared(page);
    expect(before).toMatchObject({ embeddings: false });
    const { rows, meaning } = await open(page);

    // A closeness no cosine similarity reaches, kept by keyboard.
    const closeness = rows.getByRole("textbox", { name: "Closeness needed" });
    await closeness.fill("2");
    await closeness.press("Enter");
    // Said in the person's words, never the setting's field names.
    const alert = rows.getByRole("alert");
    await expect(alert).toHaveText(
      "Not saved. Set Closeness needed to a number from -1 to 1.",
    );
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(closeness).toHaveAttribute("aria-invalid", "true");
    expect(await declared(page)).toEqual(before);

    // On, with no model named: refused, the model marked.
    if (
      (before as { embedding_model?: string }).embedding_model === undefined
    ) {
      await meaning.focus();
      await page.keyboard.press("Space");
      await expect(alert).toHaveText(
        "Not saved. Choose a meaning model first.",
      );
      await expect(
        rows.getByRole("combobox", { name: "Meaning model" }),
      ).toHaveAttribute("aria-invalid", "true");
      await expect(meaning).toHaveAttribute("aria-checked", "false");
      expect(await declared(page)).toEqual(before);
    }
    await rows.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(
        `board-search-setting-refused-${testInfo.project.name}.png`,
      ),
      animations: "disabled",
    });
    // The browser logs each refused write the bridge made, one per refusal
    // asked for above; anything else is an error of the page's own.
    const refusedWrite =
      "Failed to load resource: the server responded with a status of 400 (Bad Request)";
    const asked =
      (before as { embedding_model?: string }).embedding_model === undefined
        ? 2
        : 1;
    expect(
      consoleErrors.filter((e) => e === refusedWrite),
      consoleErrors.join("\n"),
    ).toHaveLength(asked);
    expect(
      consoleErrors.filter((e) => e !== refusedWrite),
      consoleErrors.join("\n"),
    ).toEqual([]);
  });
});
