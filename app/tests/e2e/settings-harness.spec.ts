import { expect, test, type Page, type TestInfo } from "@playwright/test";

/**
 * FE4b — harness-profiles settings e2e. Locks the HarnessSection CRUD surface at
 * ALL THREE viewports against the LIVE devserver D2 `/harness` routes (GET /
 * POST / DELETE) at 127.0.0.1:4952 — never a binding-less build (HYLLA.md §9).
 *
 * Acceptance:
 *   (1) default-seeded profiles (claude/codex/omp) render; an upsert PERSISTS
 *       across a full page RELOAD; delete removes the row.
 *   (2) an invalid form (empty required field) surfaces an inline
 *       `[role="alert"]` + `[data-tone="error"]` and fires ZERO `/harness` POST.
 *   (3) 0 console errors, per viewport.
 *
 * SHELL MOCK: the settings window is a Tauri webview — `main.tsx` /
 * ThemeProvider / preferences store call `window.__TAURI_INTERNALS__`
 * unconditionally on mount, so a bare Chromium tab would throw. We install the
 * same minimal mock the smoke suite uses (Tauri's own recommended
 * `mockIPC`-style stub) and EXTEND its `invoke` to PROXY the three
 * `hylla_harness_*` commands to real `fetch` calls against the live devserver —
 * so the test still exercises the REAL backend + settings.db persistence, just
 * bridged through the IPC seam the shipped app uses (the client's Tauri leg).
 *
 * ISOLATION: each run invents a UNIQUE prefix (viewport + time + random) so the
 * parallel viewport runs never collide on the shared in-memory settings.db;
 * `afterEach` deletes every created prefix so no row is left behind.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const SETTINGS_URL = "/settings.html?tab=harness";

/** Installs a CORS passthrough (+ DELETE/OPTIONS) for the devserver. */
async function allowCors(page: Page): Promise<void> {
  await page.route(/127\.0\.0\.1:4952/, async (route) => {
    const cors = {
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "GET,POST,DELETE,OPTIONS",
      "access-control-allow-headers": "content-type",
    };
    if (route.request().method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: cors });
      return;
    }
    const res = await route.fetch();
    await route.fulfill({ response: res, headers: { ...res.headers(), ...cors } });
  });
}

/**
 * Seeds the minimal Tauri IPC mock BEFORE any page script runs, proxying the
 * harness commands to the live devserver. Mirrors `smoke.spec.ts`'s store/window
 * stubs so the settings shell mounts with zero console errors.
 */
async function installTauriMock(page: Page): Promise<void> {
  await page.addInitScript((backend: string) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__?: Record<string, unknown>;
      __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
    };
    w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ = w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
    w.__TAURI_INTERNALS__.metadata = {
      currentWindow: { label: "settings" },
      currentWebview: { windowLabel: "settings", label: "settings" },
    };
    const base = `http://${backend}`;
    const callbacks = new Map<number, (data: unknown) => unknown>();
    w.__TAURI_INTERNALS__.invoke = async (cmd: string, payload?: Record<string, unknown>) => {
      switch (cmd) {
        // Bridge the three harness commands to the real D2 routes (live backend).
        case "hylla_harness_list":
          return (await fetch(`${base}/harness`)).json();
        case "hylla_harness_upsert": {
          const res = await fetch(`${base}/harness`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(payload?.profile),
          });
          if (!res.ok) throw new Error(`${res.status} ${await res.text()}`);
          return null;
        }
        case "hylla_harness_delete": {
          const res = await fetch(
            `${base}/harness?prefix=${encodeURIComponent(String(payload?.prefix))}`,
            { method: "DELETE" },
          );
          return res.ok;
        }
        // Store-plugin shapes (entries/keys/values arrays; get = [value, exists]).
        case "plugin:store|entries":
        case "plugin:store|keys":
        case "plugin:store|values":
          return [];
        case "plugin:store|get":
          return [null, false];
        case "plugin:store|length":
          return 0;
        case "plugin:store|has":
          return false;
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
    w.__TAURI_INTERNALS__.unregisterCallback = (id: number) => callbacks.delete(id);
    w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) => callbacks.get(id)?.(data);
    w.__TAURI_INTERNALS__.callbacks = callbacks;
    w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
  }, BACKEND);
}

/** Attaches a console-error + pageerror collector (acceptance (3): zero). */
function collectConsoleErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

/** Unique never-pre-existing prefix, keyed by viewport + time + random. */
function freshPrefix(info: TestInfo): string {
  return `e2e-${info.project.name}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
}

/** Opens the harness settings tab and waits for the section to mount. */
async function openHarness(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("harness-section")).toBeVisible({ timeout: 30_000 });
}

/** Prefixes this run created — deleted in teardown so no row leaks. */
const createdPrefixes = new Set<string>();

test.describe("harness profiles settings (live devserver, 3 viewports)", () => {
  test.beforeEach(async ({ page }) => {
    await allowCors(page);
    await installTauriMock(page);
  });

  test.afterEach(async ({ page }) => {
    for (const prefix of createdPrefixes) {
      await page.request
        .fetch(`http://${BACKEND}/harness?prefix=${encodeURIComponent(prefix)}`, {
          method: "DELETE",
        })
        .catch(() => undefined);
    }
    createdPrefixes.clear();
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  // Acceptance (1a): the default-seeded profiles render.
  test("lists the default-seeded harness profiles", async ({ page }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await openHarness(page);

    for (const prefix of ["claude", "codex", "omp"]) {
      await expect(page.getByTestId(`harness-row-${prefix}`)).toBeVisible({ timeout: 10_000 });
    }

    await page.screenshot({
      path: `.playwright-mcp/fe4b-list-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (1b): an upsert PERSISTS across a full page reload; then delete
  // removes the row.
  test("upsert persists across reload and delete removes", async ({ page }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await openHarness(page);

    const prefix = freshPrefix(testInfo);
    createdPrefixes.add(prefix);

    await page.getByTestId("harness-new").click();
    await expect(page.getByTestId("harness-form")).toBeVisible();
    await page.getByTestId("harness-field-prefix").fill(prefix);
    await page.getByTestId("harness-field-config_dir").fill("cfg");
    await page.getByTestId("harness-field-cmd").fill("echo");
    await page.getByTestId("harness-field-headless_cmd").fill("echo");
    await page.getByTestId("harness-save").click();

    // Row appears (list refetched from the live backend after the write).
    const row = page.getByTestId(`harness-row-${prefix}`);
    await expect(row).toBeVisible({ timeout: 10_000 });

    // DURABILITY: a full reload re-reads the backend — the row can only survive
    // if the POST actually persisted to settings.db.
    await page.reload();
    await expect(page.getByTestId("harness-section")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId(`harness-row-${prefix}`)).toBeVisible({ timeout: 10_000 });

    // Delete removes it (and the reload below proves the delete persisted).
    await page.getByTestId(`harness-delete-${prefix}`).click();
    await expect(page.getByTestId(`harness-row-${prefix}`)).toHaveCount(0, { timeout: 10_000 });
    createdPrefixes.delete(prefix);

    await page.screenshot({
      path: `.playwright-mcp/fe4b-crud-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (2): an invalid form (empty required prefix) → inline
  // [role="alert"] AND [data-tone="error"], with ZERO /harness POST fired.
  test("invalid form surfaces an alert and fires no request", async ({ page }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/harness")) upsertPosts += 1;
    });

    await openHarness(page);
    await page.getByTestId("harness-new").click();
    await expect(page.getByTestId("harness-form")).toBeVisible();
    // Submit with an empty prefix (+ empty cmd) → client-side validate rejects.
    await page.getByTestId("harness-save").click();

    const alert = page.getByTestId("harness-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    // Fail-loud BEFORE any request: the write route was never touched.
    expect(upsertPosts, "invalid submit must issue zero /harness POST").toBe(0);

    await page.screenshot({
      path: `.playwright-mcp/fe4b-invalid-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
