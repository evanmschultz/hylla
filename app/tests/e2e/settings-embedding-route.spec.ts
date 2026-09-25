import { expect, test, type Page, type TestInfo } from "@playwright/test";
import type { ModelSettingWire, ProviderSettingWire } from "@/lib/hylla";
import { collectBrowserErrors } from "./console-collectors";

/**
 * The embedding route panel, against the LIVE devserver at 127.0.0.1:4952
 * (playwright.config.ts `webServer`), never a binding-less Vite (§9).
 *
 * TWO ORACLES.
 *
 * (1) THE SECRET RULE: a key VALUE pasted where the variable NAME belongs is
 * REFUSED, and NO row lands — not the provider row it was pasted into, and not
 * the model row the save would have written next. A panel that stored it, or
 * that refused the provider and wrote the model anyway, reddens here.
 *
 * (2) The declaration is expressible END TO END: a route entered in the UI
 * reads back from the backend as both halves, with the key held as a NAME.
 *
 * ISOLATION: the settings.db is shared across viewport projects. The refusal
 * test writes nothing by construction and runs everywhere; the round trip
 * mutates the canonical `models.embed_content` row, so it runs on ONE project
 * and restores whatever was there before.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const ORIGIN = `http://${BACKEND}`;
const SETTINGS_URL = "/settings.html?tab=models";

/** The algo id ingest reads; canonical and therefore shared. */
const ALGO_ID = "embed_content";

/** The one project allowed to mutate the shared `embed_content` row. */
const WRITER_PROJECT = "desktop-1280x800";

/**
 * Two key-shaped entries, refused by DIFFERENT halves of the screen, so one
 * passing cannot excuse the other.
 *
 * `client` is the ordinary paste: lowercase and dashes, so the panel refuses it
 * in plain words before anything is sent. `backend` is uppercase with no
 * dashes, so it passes the panel's shape test and is refused by
 * `EnvVarName::parse` for its underscore-free run — which is the half that
 * actually guards the write.
 */
const KEY_PASTES = {
  client: "sk-or-v1-9f3c2b7a41de8c05b6a29d7e4f10c83b",
  backend: "SKORV19F3C2B7A41DE8C05B6A29D7E4F10C83B",
} as const;

/** Installs the Tauri shell the settings window mounts under, IPC bridged live. */
async function installTauriBridge(page: Page): Promise<void> {
  await page.addInitScript((origin: string) => {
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
    const callbacks = new Map<number, (data: unknown) => unknown>();
    // Tauri IPC Err values cross as strings; preserving the live backend detail
    // is what lets a refused write reach the panel's alert unaltered.
    const checked = async (url: string, init?: RequestInit) => {
      const response = await fetch(url, init);
      if (!response.ok) {
        return Promise.reject(`${response.status} ${await response.text()}`);
      }
      return response;
    };
    w.__TAURI_INTERNALS__.invoke = async (
      cmd: string,
      payload?: Record<string, unknown>,
    ) => {
      switch (cmd) {
        case "hylla_model_settings_list":
          return (await checked(`${origin}/model_settings`)).json();
        case "hylla_model_settings_upsert":
          await checked(`${origin}/model_settings`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(payload?.setting),
          });
          return null;
        case "hylla_provider_settings_list":
          return (await checked(`${origin}/provider_settings`)).json();
        case "hylla_provider_settings_upsert":
          await checked(`${origin}/provider_settings`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(payload?.setting),
          });
          return null;
        case "hylla_provider_settings_delete": {
          const id = encodeURIComponent(String(payload?.providerId));
          const response = await fetch(
            `${origin}/provider_settings?provider_id=${id}`,
            {
              method: "DELETE",
            },
          );
          if (response.status === 404) return false;
          if (!response.ok)
            throw new Error(`${response.status} ${await response.text()}`);
          return true;
        }
        case "secrets_get_all":
          return Array.isArray(payload?.accounts)
            ? payload.accounts.map(() => null)
            : [];
        case "secrets_get":
          return null;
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
    w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
      callbacks.delete(id);
    w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
      callbacks.get(id)?.(data);
    w.__TAURI_INTERNALS__.callbacks = callbacks;
    w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
  }, ORIGIN);
}

/** Canonical `[a-z0-9_]` provider id, unique per project and test. */
function freshProviderId(info: TestInfo): string {
  const project = info.project.name.toLowerCase().replace(/[^a-z0-9]+/g, "_");
  return `er_${project}_${Date.now()}_${Math.floor(Math.random() * 1e6)}`;
}

/** Provider rows this run created; teardown removes them. */
const liveProviders = new Set<string>();

async function providerRows(page: Page): Promise<ProviderSettingWire[]> {
  const response = await page.request.get(`${ORIGIN}/provider_settings`);
  expect(response.ok(), await response.text()).toBe(true);
  return (await response.json()) as ProviderSettingWire[];
}

async function embedModelRow(
  page: Page,
): Promise<ModelSettingWire | undefined> {
  const response = await page.request.get(`${ORIGIN}/model_settings`);
  expect(response.ok(), await response.text()).toBe(true);
  const rows = (await response.json()) as ModelSettingWire[];
  return rows.find((row) => row.algo_id === ALGO_ID);
}

/** Opens the models tab and waits for the panel's first load to settle. */
async function openPanel(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("embed-route-panel")).toBeVisible({
    timeout: 30_000,
  });
  await expect(page.getByTestId("embed-route-panel")).not.toContainText(
    "Loading",
    {
      timeout: 10_000,
    },
  );
}

/** Fills every field of the form, leaving the key field to the caller. */
async function fillRoute(page: Page, model: string): Promise<void> {
  await page.getByLabel("Model", { exact: true }).fill(model);
  await page
    .getByLabel("Endpoint", { exact: true })
    .fill("https://openrouter.ai/api/v1");
  await page.getByLabel("Vector size", { exact: true }).fill("1536");
  await page.getByText("Limits and timeouts").click();
  await page.getByLabel("Token limit", { exact: true }).fill("8191");
  await page.getByLabel("Tokenizer", { exact: true }).fill("cl100k_base");
  await page.getByLabel("Over the limit", { exact: true }).click();
  await page.getByRole("option", { name: "Skip it and say so" }).click();
  await page.getByLabel("Request timeout", { exact: true }).fill("30000");
  await page.getByLabel("Connect timeout", { exact: true }).fill("5000");
}

test.describe("the embedding route is declarable, and a pasted key is refused", () => {
  test.beforeEach(async ({ page }) => {
    await installTauriBridge(page);
  });

  test.afterEach(async ({ page }) => {
    for (const id of liveProviders) {
      const response = await page.request.delete(
        `${ORIGIN}/provider_settings?provider_id=${encodeURIComponent(id)}`,
      );
      expect([204, 404]).toContain(response.status());
    }
    liveProviders.clear();
  });

  for (const [half, paste] of Object.entries(KEY_PASTES)) {
    test(`a key VALUE refused by the ${half} writes nothing at all`, async ({
      page,
    }, testInfo) => {
      const errors = collectBrowserErrors(page, { withSource: true });
      const providerId = freshProviderId(testInfo);
      const before = await embedModelRow(page);

      await openPanel(page);
      await page.getByTestId("embed-route-edit").click();
      await expect(page.getByTestId("embed-route-form")).toBeVisible();

      await fillRoute(page, `${providerId}/openai/text-embedding-3-small`);
      // The hazard: a key VALUE typed into the field that takes its NAME.
      await page.getByLabel("Key variable name", { exact: true }).fill(paste);
      await page.getByTestId("embed-route-save").click();

      const alert = page.getByTestId("embed-route-error");
      await expect(alert).toBeVisible();
      await expect(alert).toHaveAttribute("role", "alert");
      await expect(alert).toHaveAttribute("data-tone", "error");
      // The refusal never echoes the paste back at the person who made it.
      await expect(alert).not.toContainText(paste);

      // NOTHING landed: not the provider row, not the model row behind it.
      const rows = await providerRows(page);
      expect(
        rows.map((r) => r.provider_id),
        "a refused declaration must create no provider row",
      ).not.toContain(providerId);
      expect(
        JSON.stringify(rows),
        "no stored row may contain the pasted key",
      ).not.toContain(paste);
      expect(await embedModelRow(page)).toEqual(before);
      // The bridge stands in for Tauri IPC with a page-side fetch, so Chrome
      // logs the backend's refusal as a failed resource. That 400 IS the
      // refusal under test, and real IPC logs nothing; any other error stays.
      const refusalLog = `${ORIGIN}/provider_settings: Failed to load resource: the server responded with a status of 400 (Bad Request)`;
      const unexpected = errors.filter(
        (entry) => !(half === "backend" && entry === refusalLog),
      );
      expect(unexpected, unexpected.join("\n")).toHaveLength(0);
    });
  }

  test("the whole route round-trips, with the key held as a NAME", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    const errors = collectBrowserErrors(page);
    const providerId = freshProviderId(testInfo);
    const model = `${providerId}/openai/text-embedding-3-small`;
    const before = await embedModelRow(page);

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await fillRoute(page, model);
    await page
      .getByLabel("Key variable name", { exact: true })
      .fill("OPENROUTER_API_KEY");
    liveProviders.add(providerId);
    await page.getByTestId("embed-route-save").click();
    await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

    const stored = (await providerRows(page)).find(
      (r) => r.provider_id === providerId,
    );
    expect(stored?.setting).toEqual({
      base_url: "https://openrouter.ai/api/v1",
      auth_mode: "api_key",
      key_env_var: "OPENROUTER_API_KEY",
      timeout_ms: 30_000,
      connect_timeout_ms: 5_000,
    });
    expect((await embedModelRow(page))?.setting).toEqual({
      model,
      embedding_dim: 1536,
      max_input_tokens: 8191,
      tokenizer: "cl100k_base",
      fallback_policy: "reject",
    });

    // And the panel says what is declared, without re-opening the form.
    const summary = page.getByTestId("embed-route-summary");
    await expect(summary).toContainText(model);
    await expect(summary).toContainText("OPENROUTER_API_KEY");
    await testInfo.attach("embedding-route-declared", {
      body: await page.screenshot({ fullPage: true }),
      contentType: "image/png",
    });

    // Restore whatever the shared row held before this test.
    if (before) {
      const response = await page.request.post(`${ORIGIN}/model_settings`, {
        data: before,
      });
      expect(response.status(), await response.text()).toBe(204);
    } else {
      const response = await page.request.delete(
        `${ORIGIN}/model_settings?algo_id=${ALGO_ID}`,
      );
      expect([204, 404]).toContain(response.status());
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
