import type {
  AlgoModelSetting,
  ModelSettingWire,
  ProviderSetting,
  ProviderSettingWire,
} from "@/lib/hylla";
import type { Page, Route, TestInfo } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { expect, test } from "./strict-page";

/**
 * The embedding route panel, against the LIVE devserver at 127.0.0.1:4952
 * (playwright.config.ts `webServer`), never a binding-less Vite (§9).
 *
 * THREE ORACLES.
 *
 * (1) THE SECRET RULE: a key VALUE pasted where the variable NAME belongs is
 * REFUSED, and NO row lands — not the provider row it was pasted into, and not
 * the model row the save would have written next. A panel that stored it, or
 * that refused the provider and wrote the model anyway, reddens here.
 *
 * (2) The declaration is expressible END TO END: a route entered in the UI
 * reads back from the backend as both halves, with the key held as a NAME.
 *
 * (3) This form edits a SLICE of two rows a settings write REPLACES WHOLE, so a
 * leaf it has no field for — declared through MCP, TOML or the algo-models
 * panel — must SURVIVE a save. `Required<...>` on both fixtures is the range: a
 * leaf added to either mirror without a value here fails `tsc`, so the oracle
 * cannot quietly stop witnessing the drop it exists to catch. The carrying
 * tests cover a read that SUCCEEDED; the last test covers the other half, where
 * the read failed and there is no stored row to carry from at all.
 *
 * ISOLATION: the settings.db is shared across viewport projects. The refusal
 * test writes nothing by construction and runs everywhere; the two that mutate
 * the canonical `models.embed_content` row run on ONE project and restore
 * whatever was there before.
 *
 * SERIAL, and that is a correctness requirement rather than a speed trade.
 * `models.embed_content` is CANONICAL — ingest reads that exact id, so no test
 * here may mint its own. Under `fullyParallel` a writer's seeded row is visible
 * to a reader mid-flight, and the reader's verdict is then decided by
 * scheduling: measured, one writer's fixture leaves surfaced inside another
 * test's whole-object assertion.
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

/**
 * The ONE browser error each half is allowed to produce, or `null` for none.
 *
 * The client half sends nothing, so any console error is a defect. The backend
 * half provokes a 400 ON PURPOSE and Chromium logs every failed resource load,
 * so a bare "no errors" assertion there asserts something that cannot be true.
 * The claim worth making is narrower and stronger: the refusal appears on the
 * PROVIDER route with that status, and NOTHING ELSE appears.
 */
const REFUSAL_ERRORS = {
  client: null,
  backend: /\b400\b/,
} as const satisfies Record<keyof typeof KEY_PASTES, RegExp | null>;

/**
 * Errors beyond the one the refusal is allowed to raise.
 *
 * Path-scoped as well as status-scoped, so a 400 from some OTHER request stays
 * loud — a filter on the status alone would swallow it.
 */
function unexpectedErrors(errors: string[], allowed: RegExp | null): string[] {
  if (allowed === null) return errors;
  return errors.filter(
    (message) =>
      !(message.includes("/provider_settings") && allowed.test(message)),
  );
}

/**
 * A provider row carrying EVERY leaf the mirror declares, including the ones
 * this form has no field for. Values are distinct so a swap reads like a drop.
 */
const SEEDED_PROVIDER: Required<ProviderSetting> = {
  base_url: "https://openrouter.ai/api/v1",
  auth_mode: "api_key",
  key_env_var: "OPENROUTER_API_KEY",
  timeout_ms: 30_000,
  connect_timeout_ms: 5_000,
  response_format: '{"type":"json_object"}',
};

/**
 * The repointing destination, keyed — EVERY leaf differs from the source's,
 * including the one this form has no field for. Identical values would make the
 * overwrite a no-op in the fixture and green in the report: the row would be
 * rewritten with its own values and read back unchanged.
 */
const DESTINATION_KEYED: Required<ProviderSetting> = {
  base_url: "http://127.0.0.1:11434/v1",
  auth_mode: "api_key",
  key_env_var: "OLLAMA_API_KEY",
  timeout_ms: 90_000,
  connect_timeout_ms: 9_000,
  response_format: '{"type":"json_schema"}',
};

/**
 * The same destination as an OPEN endpoint, because one shape cannot range over
 * `auth_mode`: a destination sharing the source's mode makes that leaf a no-op
 * no assertion can see. It is the leaf whose miss re-opens the key-name
 * clobber — repointing an `api_key` route here must not write `api_key` and the
 * source's key NAME onto a provider that takes neither.
 *
 * `key_env_var` is absent rather than blank, which is the declaration an open
 * endpoint actually has; `Required<Omit<…>>` keeps every other leaf range-locked.
 */
const DESTINATION_OPEN: Required<Omit<ProviderSetting, "key_env_var">> = {
  base_url: "http://127.0.0.1:1234/v1",
  auth_mode: "none",
  timeout_ms: 75_000,
  connect_timeout_ms: 7_000,
  response_format: '{"type":"json_schema"}',
};

/** Both destinations, each with the words its test title reads. */
const DESTINATIONS = [
  ["an api-key endpoint", DESTINATION_KEYED],
  ["an OPEN endpoint", DESTINATION_OPEN],
] as const;

/**
 * The sentence the switch note must carry, DERIVED from the destination.
 *
 * Written once from the row's own shape rather than pinned per test: an open
 * endpoint loads no key field, so a note naming a key sends a screen-reader
 * user to a control that is not on the screen — and a spec that pins the same
 * sentence for both shapes locks that in instead of catching it.
 */
function switchNote(destination: ProviderSetting, providerId: string): string {
  const fields =
    destination.auth_mode === "api_key"
      ? "endpoint, key and timeouts"
      : "endpoint and timeouts";
  return `Loaded the ${fields} saved for ${providerId}.`;
}

/** The model half of the same seeding, `model` supplied per run. */
const SEEDED_MODEL: Required<Omit<AlgoModelSetting, "model">> = {
  reasoning_effort: "high",
  max_input_tokens: 8191,
  max_batch_tokens: 300_000,
  max_batch_items: 96,
  max_batch_bytes: 400_000,
  embedding_dim: 1536,
  request_dimensions: false,
  tokenizer: "cl100k_base",
  fallback_policy: "reject",
  margin: 16,
};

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
        case "hylla_app_store_entries":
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
  await pressOn(page, page.getByText("Limits and timeouts"));
  await page.getByLabel("Token limit", { exact: true }).fill("8191");
  await page.getByLabel("Tokenizer", { exact: true }).fill("cl100k_base");
  await page.getByLabel("Over the limit", { exact: true }).click();
  await page.getByRole("option", { name: "Skip it and say so" }).click();
  await page.getByLabel("Request timeout", { exact: true }).fill("30000");
  await page.getByLabel("Connect timeout", { exact: true }).fill("5000");
}

test.describe.configure({ mode: "serial" });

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

  for (const half of ["client", "backend"] as const) {
    const paste = KEY_PASTES[half];
    const allowed = REFUSAL_ERRORS[half];
    test(`a key VALUE refused by the ${half} writes nothing at all`, async ({
      page,
      browserErrors,
    }, testInfo) => {
      if (half === "backend") {
        browserErrors.expect(
          /^Failed to load resource: the server responded with a status of 400 \(Bad Request\)$/,
        );
      }
      // Prefixed: sorting an expected refusal from an unrelated failure needs
      // the REQUEST PATH, which the message text alone does not carry.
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
      // Positive control on the filter: the half that is SUPPOSED to reach the
      // wire must be seen doing it, so a refusal that silently stopped short
      // cannot pass as a clean console.
      if (allowed !== null) {
        expect(
          errors.join("\n"),
          "the backend refusal must actually reach the wire",
        ).toMatch(allowed);
      }
      const unexpected = unexpectedErrors(errors, allowed);
      expect(unexpected, unexpected.join("\n")).toHaveLength(0);
    });
  }

  test("the fallback choice stays controlled at each viewport", async ({
    page,
  }, info) => {
    const warnings: string[] = [];
    page.on("console", (message) => {
      if (
        message.type() === "warning" &&
        /changing from uncontrolled to controlled|changing from controlled to uncontrolled/.test(
          message.text(),
        )
      )
        warnings.push(message.text());
    });
    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await fillRoute(page, "openrouter/openai/text-embedding-3-small");
    await expect(
      page.getByLabel("Over the limit", { exact: true }),
    ).toContainText("Skip it and say so");
    await page.getByLabel("Model", { exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath("embedding-form-top.png") });
    await page.getByTestId("embed-route-save").scrollIntoViewIfNeeded();
    await page.screenshot({
      path: info.outputPath("embedding-form-bottom.png"),
    });
    await page.getByTestId("embed-route-cancel").click();
    expect(warnings, warnings.join("\n")).toEqual([]);
  });

  test("the whole route round-trips, with the key held as a NAME", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    const errors = collectBrowserErrors(page);
    const selectWarnings: string[] = [];
    page.on("console", (message) => {
      if (
        message.type() === "warning" &&
        /changing from uncontrolled to controlled|changing from controlled to uncontrolled/.test(
          message.text(),
        )
      ) {
        selectWarnings.push(message.text());
      }
    });
    const providerId = freshProviderId(testInfo);
    const model = `${providerId}/openai/text-embedding-3-small`;
    const before = await embedModelRow(page);

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await fillRoute(page, model);
    expect(selectWarnings, selectWarnings.join("\n")).toEqual([]);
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

  test("a leaf this form has no field for survives a save", async ({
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

    // Declared the way MCP or a TOML file declares it: every leaf populated,
    // several of which this form cannot show and therefore cannot retype.
    liveProviders.add(providerId);
    const seeded: readonly (readonly [string, unknown])[] = [
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: providerId, setting: SEEDED_PROVIDER, updated_at: 0 },
      ],
      [
        `${ORIGIN}/model_settings`,
        {
          algo_id: ALGO_ID,
          setting: { model, ...SEEDED_MODEL },
          updated_at: 0,
        },
      ],
    ];
    for (const [url, data] of seeded) {
      const response = await page.request.post(url, { data });
      expect(response.status(), await response.text()).toBe(204);
    }

    // The ordinary move this bug hides behind: open the form to change ONE
    // number, and save.
    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();
    await pressOn(page, page.getByText("Limits and timeouts"));
    await page.getByLabel("Request timeout", { exact: true }).fill("45000");
    await page.getByTestId("embed-route-save").click();
    await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

    const stored = (await providerRows(page)).find(
      (r) => r.provider_id === providerId,
    );
    expect(
      stored?.setting,
      "a save that rebuilds the row from its own fields ERASES the rest",
    ).toEqual({ ...SEEDED_PROVIDER, timeout_ms: 45_000 });
    expect((await embedModelRow(page))?.setting).toEqual({
      model,
      ...SEEDED_MODEL,
    });

    // The one leaf that must NOT be carried: switching to an open endpoint has
    // to REMOVE the key name, and the field is hidden in that mode — so if the
    // switch does not clear it, nothing on screen can. Everything else still
    // survives, which is what separates "carried" from "carried blindly".
    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();
    await page.getByLabel("Sign in with", { exact: true }).click();
    await page
      .getByRole("option", { name: "Nothing — open endpoint", exact: true })
      .click();
    await expect(
      page.getByLabel("Key variable name", { exact: true }),
    ).toHaveCount(0);
    await page.getByTestId("embed-route-save").click();
    await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

    const open = (await providerRows(page)).find(
      (r) => r.provider_id === providerId,
    );
    const { key_env_var: _gone, ...withoutKey } = SEEDED_PROVIDER;
    expect(
      open?.setting,
      "an open endpoint must drop the key name and keep everything else",
    ).toEqual({ ...withoutKey, auth_mode: "none", timeout_ms: 45_000 });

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

  for (const [shape, destination] of DESTINATIONS) {
    test(`repointing at ${shape} that is ALREADY DECLARED keeps that row's leaves`, async ({
      page,
    }, testInfo) => {
      test.skip(
        testInfo.project.name !== WRITER_PROJECT,
        `the canonical ${ALGO_ID} row is shared; one project writes it`,
      );
      const errors = collectBrowserErrors(page);
      const from = `${freshProviderId(testInfo)}_from`;
      const to = `${freshProviderId(testInfo)}_to`;
      const before = await embedModelRow(page);

      liveProviders.add(from);
      liveProviders.add(to);
      const seeded: readonly (readonly [string, unknown])[] = [
        [
          `${ORIGIN}/provider_settings`,
          { provider_id: from, setting: SEEDED_PROVIDER, updated_at: 0 },
        ],
        [
          `${ORIGIN}/provider_settings`,
          { provider_id: to, setting: destination, updated_at: 0 },
        ],
        [
          `${ORIGIN}/model_settings`,
          {
            algo_id: ALGO_ID,
            setting: {
              model: `${from}/openai/text-embedding-3-small`,
              ...SEEDED_MODEL,
            },
            updated_at: 0,
          },
        ],
      ];
      for (const [url, data] of seeded) {
        const response = await page.request.post(url, { data });
        expect(response.status(), await response.text()).toBe(204);
      }

      // The move: retype ONLY the model, so the route now names a provider that
      // already exists. The form loaded the OTHER provider's row, so the write
      // target is not the row the panel is holding.
      await openPanel(page);
      await page.getByTestId("embed-route-edit").click();
      await expect(page.getByTestId("embed-route-form")).toBeVisible();
      await page
        .getByLabel("Model", { exact: true })
        .fill(`${to}/openai/text-embedding-3-small`);
      // What the save writes must be on screen BEFORE it is written: the fields
      // now describe the destination, and the switch says so.
      await expect(page.getByLabel("Endpoint", { exact: true })).toHaveValue(
        destination.base_url,
      );
      const keyField = page.getByLabel("Key variable name", { exact: true });
      if ("key_env_var" in destination) {
        await expect(keyField).toHaveValue(destination.key_env_var);
      } else {
        // The discriminating half: the mode followed the repoint, so the key
        // field is GONE. A loader that missed `auth_mode` would leave it on
        // screen holding the source's name and write both onto this row.
        await expect(keyField).toHaveCount(0);
        await expect(
          page.getByLabel("Sign in with", { exact: true }),
        ).toContainText("Nothing — open endpoint");
      }
      // The note is PAST tense on purpose: it reports the load, and the load is
      // still what happened after the person edits a field. A present-tense
      // claim about what the fields hold goes false on the next keystroke, and
      // the condition behind this note cannot see one — so the tense is the
      // whole correctness of the sentence, and it is pinned verbatim.
      //
      // And it must name the fields THIS destination actually loaded: at an
      // open endpoint there is no key field, so `switchNote` ranges over the
      // shape rather than repeating one sentence for both.
      const note = page.getByTestId("embed-route-provider-switched");
      await expect(note).toHaveText(switchNote(destination, to));
      if (!("key_env_var" in destination)) {
        await expect(
          note,
          "the only sentence a screen reader hears about the switch must not name a control that is not on the screen",
        ).not.toContainText("key");
      }
      await page.getByLabel("Endpoint", { exact: true }).fill("http://edited");
      await expect(
        note,
        "the note reports the LOAD, so an edit must not make it lie",
      ).toHaveText(switchNote(destination, to));
      await page
        .getByLabel("Endpoint", { exact: true })
        .fill(destination.base_url);

      // Read the surface, not just its state (HYLLA.md Rule Zero): this note is
      // the only thing telling a person five fields moved under them.
      await testInfo.attach(`embed-route-switched-${shape}`, {
        body: await page.getByTestId("embed-route-form").screenshot(),
        contentType: "image/png",
      });

      await page.getByTestId("embed-route-save").click();
      await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

      const rows = await providerRows(page);
      expect(
        rows.find((r) => r.provider_id === to)?.setting,
        "an EXISTING provider row must not lose leaves this form has no field for",
      ).toEqual(destination);
      expect(
        rows.find((r) => r.provider_id === from)?.setting,
        "the provider the route left must be untouched",
      ).toEqual(SEEDED_PROVIDER);
      expect((await embedModelRow(page))?.setting).toEqual({
        model: `${to}/openai/text-embedding-3-small`,
        ...SEEDED_MODEL,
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
  }

  test("the switch note is announced, not just shown", async ({
    page,
  }, testInfo) => {
    // The only signal that five fields moved is a line of text, and the person
    // it was written for is typing in the field above it — so a line that
    // reaches the screen and nothing else reaches nobody (HYLLA.md Rule Zero).
    // Writes no canonical row: this one repoints and never saves, so it runs at
    // every viewport.
    const errors = collectBrowserErrors(page);
    const to = `${freshProviderId(testInfo)}_to`;
    liveProviders.add(to);
    const seeded = await page.request.post(`${ORIGIN}/provider_settings`, {
      data: { provider_id: to, setting: DESTINATION_KEYED, updated_at: 0 },
    });
    expect(seeded.status(), await seeded.text()).toBe(204);

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();

    // BEFORE the switch the region is already there with nothing to say. That
    // order is the whole mechanism: a live region that arrives carrying its
    // words is announced unevenly, so this is what makes the announcement a
    // property of the page rather than of one screen reader's timing.
    const note = page.getByTestId("embed-route-provider-switched");
    await expect(note).toHaveCount(1);
    await expect(
      note,
      "a polite live region, so the words wait for a gap in the typing",
    ).toHaveAttribute("role", "status");
    await expect(note).toBeEmpty();

    // Stamped from outside React, so it survives a re-render and CANNOT survive
    // a remount: reading it back after the switch is what separates "the region
    // was mounted first" from "a fresh element appeared with the text".
    await note.evaluate((el: HTMLElement) => {
      el.dataset.mountedBefore = "yes";
    });

    await page
      .getByLabel("Model", { exact: true })
      .fill(`${to}/openai/text-embedding-3-small`);
    await expect(note).toHaveText(switchNote(DESTINATION_KEYED, to));
    await expect(
      note,
      "the words must arrive IN the region that was already there",
    ).toHaveAttribute("data-mounted-before", "yes");
    await expect(note).toHaveAttribute("role", "status");

    // Read the surface, not just its state: the note sits UNDER the field's own
    // how-to-fill hint, so a first read still gets the instruction first.
    await testInfo.attach("embed-route-switch-announced", {
      body: await page.getByTestId("embed-route-form").screenshot(),
      contentType: "image/png",
    });

    await page.getByTestId("embed-route-cancel").click();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("repointing BACK at the route's own provider announces that load too", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    // The return trip, which is the case a note derived from STATE cannot see:
    // back at the declared provider the draft matches the declaration again, so
    // a difference test goes quiet at the exact moment five fields move for the
    // second time. The load is an EVENT; only something recorded when it
    // happened can report one.
    const errors = collectBrowserErrors(page);
    const home = `${freshProviderId(testInfo)}_home`;
    const away = `${freshProviderId(testInfo)}_away`;
    const before = await embedModelRow(page);

    liveProviders.add(home);
    liveProviders.add(away);
    const seeded: readonly (readonly [string, unknown])[] = [
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: home, setting: SEEDED_PROVIDER, updated_at: 0 },
      ],
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: away, setting: DESTINATION_KEYED, updated_at: 0 },
      ],
      [
        `${ORIGIN}/model_settings`,
        {
          algo_id: ALGO_ID,
          setting: {
            model: `${home}/openai/text-embedding-3-small`,
            ...SEEDED_MODEL,
          },
          updated_at: 0,
        },
      ],
    ];
    for (const [url, data] of seeded) {
      const response = await page.request.post(url, { data });
      expect(response.status(), await response.text()).toBe(204);
    }

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();

    const note = page.getByTestId("embed-route-provider-switched");
    const endpoint = page.getByLabel("Endpoint", { exact: true });
    const model = page.getByLabel("Model", { exact: true });

    await model.fill(`${away}/openai/text-embedding-3-small`);
    await expect(endpoint).toHaveValue(DESTINATION_KEYED.base_url);
    await expect(note).toHaveText(switchNote(DESTINATION_KEYED, away));

    // Typed while away, so the return has something of the person's to move.
    await endpoint.fill("http://typed-while-away:9999/v1");

    await model.fill(`${home}/openai/text-embedding-3-small`);
    await expect(
      endpoint,
      "returning to the declared provider RELOADS its row — the same five fields, moving again",
    ).toHaveValue(SEEDED_PROVIDER.base_url);
    await expect(
      note,
      "so it owes the same sentence; a note that goes silent here is a silent overwrite",
    ).toHaveText(switchNote(SEEDED_PROVIDER, home));

    await testInfo.attach("embed-route-switched-back", {
      body: await page.getByTestId("embed-route-form").screenshot(),
      contentType: "image/png",
    });

    // Nothing was saved: the note is the whole subject here.
    await page.getByTestId("embed-route-cancel").click();
    const rows = await providerRows(page);
    expect(rows.find((r) => r.provider_id === home)?.setting).toEqual(
      SEEDED_PROVIDER,
    );
    expect(rows.find((r) => r.provider_id === away)?.setting).toEqual(
      DESTINATION_KEYED,
    );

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

  test("the refusal NAMES the fields it replaced on screen", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    // The guard's own blast radius. Refusing puts the arrived row on screen,
    // which OVERWRITES whatever the person had typed into the same boxes — the
    // same last-read-wins loss the guard exists to prevent, aimed at them
    // instead of at the other writer. Showing the arrived values is still
    // right; doing it without a word is not, and "save again to keep them"
    // would be an instruction to commit values nobody has read.
    const errors = collectBrowserErrors(page);
    const from = `${freshProviderId(testInfo)}_from`;
    const to = `${freshProviderId(testInfo)}_to`;
    const model = `${to}/openai/text-embedding-3-small`;
    const TYPED = "http://operator-typed-this:9999/v1";
    const before = await embedModelRow(page);

    liveProviders.add(from);
    liveProviders.add(to);
    const seeded: readonly (readonly [string, unknown])[] = [
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: from, setting: SEEDED_PROVIDER, updated_at: 0 },
      ],
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: to, setting: DESTINATION_KEYED, updated_at: 0 },
      ],
      [
        `${ORIGIN}/model_settings`,
        {
          algo_id: ALGO_ID,
          setting: {
            model: `${from}/openai/text-embedding-3-small`,
            ...SEEDED_MODEL,
          },
          updated_at: 0,
        },
      ],
    ];
    for (const [url, data] of seeded) {
      const response = await page.request.post(url, { data });
      expect(response.status(), await response.text()).toBe(204);
    }

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();
    await page.getByLabel("Model", { exact: true }).fill(model);
    const endpoint = page.getByLabel("Endpoint", { exact: true });
    await expect(endpoint).toHaveValue(DESTINATION_KEYED.base_url);

    // The person's own unsaved work, in a field the refusal is about to reload.
    await endpoint.fill(TYPED);

    // The concurrent writer. `connect_timeout_ms` is deliberately LEFT ALONE so
    // the message has to discriminate: a refusal that names every field is not
    // reporting anything.
    const REWRITTEN: Required<ProviderSetting> = {
      ...DESTINATION_KEYED,
      base_url: "http://127.0.0.1:11435/v2",
      timeout_ms: 91_000,
    };
    const rewrote = await page.request.post(`${ORIGIN}/provider_settings`, {
      data: { provider_id: to, setting: REWRITTEN, updated_at: 0 },
    });
    expect(rewrote.status(), await rewrote.text()).toBe(204);

    await page.getByTestId("embed-route-save").click();

    const alert = page.getByTestId("embed-route-error");
    await expect(alert).toBeVisible();
    await expect(
      endpoint,
      "the arrived row is on screen, so the typed value is gone",
    ).toHaveValue(REWRITTEN.base_url);
    await expect(
      alert,
      "the field the person typed into must be named, or the loss is silent",
    ).toContainText("Endpoint");
    await expect(
      alert,
      "and every other field that moved with it",
    ).toContainText("Request timeout");
    await expect(
      alert,
      "a field that did NOT move must not be named — a list of all five reports nothing",
    ).not.toContainText("Connect timeout");
    await expect(
      alert,
      "nobody is told to commit values they have not looked at",
    ).not.toContainText("to keep them");
    await expect(
      alert,
      "the words the person has to act on come last and are plain",
    ).toContainText("Check them, then save again.");

    // Read the surface, not just its state (HYLLA.md Rule Zero): this alert is
    // the only place the person learns their typing is gone.
    await testInfo.attach("embed-route-refusal-names-replaced", {
      body: await page.getByTestId("embed-route-form").screenshot(),
      contentType: "image/png",
    });

    expect(
      (await providerRows(page)).find((r) => r.provider_id === to)?.setting,
      "a refused save writes nothing",
    ).toEqual(REWRITTEN);
    expect((await embedModelRow(page))?.setting).toEqual({
      model: `${from}/openai/text-embedding-3-small`,
      ...SEEDED_MODEL,
    });

    await page.getByTestId("embed-route-cancel").click();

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

  test("a provider declared WHILE the form is open is refused, not rebuilt", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    // The form's provider list is read ONCE at open, and the same settings db
    // is written by another window, the Tauri command and the operator MCP
    // tool. So "everything this save writes was on screen first" is a claim
    // about a snapshot, and this test is the one that can falsify it: the
    // destination is declared AFTER the read, which is exactly the state no
    // amount of re-reading at open would catch.
    const errors = collectBrowserErrors(page);
    const from = `${freshProviderId(testInfo)}_from`;
    const late = `${freshProviderId(testInfo)}_late`;
    const model = `${late}/openai/text-embedding-3-small`;
    const before = await embedModelRow(page);

    liveProviders.add(from);
    liveProviders.add(late);
    const seeded: readonly (readonly [string, unknown])[] = [
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: from, setting: SEEDED_PROVIDER, updated_at: 0 },
      ],
      [
        `${ORIGIN}/model_settings`,
        {
          algo_id: ALGO_ID,
          setting: {
            model: `${from}/openai/text-embedding-3-small`,
            ...SEEDED_MODEL,
          },
          updated_at: 0,
        },
      ],
    ];
    for (const [url, data] of seeded) {
      const response = await page.request.post(url, { data });
      expect(response.status(), await response.text()).toBe(204);
    }

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();

    // The concurrent writer, made deterministic. `page.request` is an
    // APIRequestContext, so this reaches the backend without the page knowing.
    const declaredLate = await page.request.post(
      `${ORIGIN}/provider_settings`,
      {
        data: { provider_id: late, setting: DESTINATION_KEYED, updated_at: 0 },
      },
    );
    expect(declaredLate.status(), await declaredLate.text()).toBe(204);

    await page.getByLabel("Model", { exact: true }).fill(model);
    // Nothing loaded it: the form's list predates the row, so the five fields
    // still describe the SOURCE. This is the state a save must refuse.
    await expect(page.getByLabel("Endpoint", { exact: true })).toHaveValue(
      SEEDED_PROVIDER.base_url,
    );
    await page.getByTestId("embed-route-save").click();

    // The refusal is ALSO the barrier: it proves the save path finished without
    // writing, so the row read below cannot race a write that is still in
    // flight. Its message names the data loss rather than the missing element,
    // because a red here IS the clobber — the row assertions after it only
    // catch a guard that warns and writes anyway.
    const alert = page.getByTestId("embed-route-error");
    await expect(
      alert,
      `a save onto ${late} — a row this form never read — must REFUSE, not rebuild it from fields describing ${from}`,
    ).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText(late);
    await expect(page.getByTestId("embed-route-form")).toBeVisible();
    expect(
      (await providerRows(page)).find((r) => r.provider_id === late)?.setting,
      "a row declared while the form was open must not be rebuilt from it",
    ).toEqual(DESTINATION_KEYED);
    expect(
      (await embedModelRow(page))?.setting,
      "a refused save writes neither row",
    ).toEqual({
      model: `${from}/openai/text-embedding-3-small`,
      ...SEEDED_MODEL,
    });

    await testInfo.attach("embed-route-declared-elsewhere", {
      body: await page.getByTestId("embed-route-form").screenshot(),
      contentType: "image/png",
    });

    // The refusal is a DETOUR, not a dead end: the row it found is now on
    // screen, and the second save writes it with its unshown leaf intact.
    await expect(page.getByLabel("Endpoint", { exact: true })).toHaveValue(
      DESTINATION_KEYED.base_url,
    );
    await expect(
      page.getByLabel("Key variable name", { exact: true }),
    ).toHaveValue(DESTINATION_KEYED.key_env_var);
    await page.getByTestId("embed-route-save").click();
    await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

    const rows = await providerRows(page);
    expect(
      rows.find((r) => r.provider_id === late)?.setting,
      "the second save keeps the leaves the refusal put on screen",
    ).toEqual(DESTINATION_KEYED);
    expect(
      rows.find((r) => r.provider_id === from)?.setting,
      "the provider the route left must be untouched",
    ).toEqual(SEEDED_PROVIDER);
    expect((await embedModelRow(page))?.setting).toEqual({
      model,
      ...SEEDED_MODEL,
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

  test("a provider CHANGED while the form is open is refused, not reverted", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    // The other half of the snapshot claim, and the harder one: the destination
    // EXISTS in the list this form read, so absence cannot catch it. It is then
    // rewritten elsewhere while the form sits open, and every field on screen
    // is now an aged copy of a row that has moved on. A save that writes them
    // back reverts an endpoint and both timeouts with nothing said — a silent
    // undo of someone else's declaration, which is the failure a last-writer
    // rule looks exactly like until it is watched.
    const errors = collectBrowserErrors(page);
    const from = `${freshProviderId(testInfo)}_from`;
    const to = `${freshProviderId(testInfo)}_to`;
    const model = `${to}/openai/text-embedding-3-small`;
    const before = await embedModelRow(page);

    liveProviders.add(from);
    liveProviders.add(to);
    const seeded: readonly (readonly [string, unknown])[] = [
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: from, setting: SEEDED_PROVIDER, updated_at: 0 },
      ],
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: to, setting: DESTINATION_KEYED, updated_at: 0 },
      ],
      [
        `${ORIGIN}/model_settings`,
        {
          algo_id: ALGO_ID,
          setting: {
            model: `${from}/openai/text-embedding-3-small`,
            ...SEEDED_MODEL,
          },
          updated_at: 0,
        },
      ],
    ];
    for (const [url, data] of seeded) {
      const response = await page.request.post(url, { data });
      expect(response.status(), await response.text()).toBe(204);
    }

    await openPanel(page);
    await page.getByTestId("embed-route-edit").click();
    await expect(page.getByTestId("embed-route-form")).toBeVisible();
    await page.getByLabel("Model", { exact: true }).fill(model);
    // The destination WAS in the list, so its row loaded and the fields are
    // honest at this instant. Everything after this is what makes them stale.
    await expect(page.getByLabel("Endpoint", { exact: true })).toHaveValue(
      DESTINATION_KEYED.base_url,
    );

    // The concurrent writer: another window, the Tauri command or the operator
    // MCP tool, made deterministic. Every field this form writes moves, so a
    // revert cannot pass as a no-op on any one of them.
    const REWRITTEN: Required<ProviderSetting> = {
      ...DESTINATION_KEYED,
      base_url: "http://127.0.0.1:11435/v2",
      key_env_var: "OLLAMA_SECOND_KEY",
      timeout_ms: 91_000,
      connect_timeout_ms: 9_100,
    };
    const rewrote = await page.request.post(`${ORIGIN}/provider_settings`, {
      data: { provider_id: to, setting: REWRITTEN, updated_at: 0 },
    });
    expect(rewrote.status(), await rewrote.text()).toBe(204);

    await page.getByTestId("embed-route-save").click();

    // The refusal is ALSO the barrier: it proves the save path finished without
    // writing, so the row read below cannot race a write still in flight.
    const alert = page.getByTestId("embed-route-error");
    await expect(
      alert,
      `a save onto ${to} — rewritten since this form read it — must REFUSE, not put the aged values back`,
    ).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText(to);
    await expect(page.getByTestId("embed-route-form")).toBeVisible();
    expect(
      (await providerRows(page)).find((r) => r.provider_id === to)?.setting,
      "a row rewritten while the form was open must not be reverted by it",
    ).toEqual(REWRITTEN);
    expect(
      (await embedModelRow(page))?.setting,
      "a refused save writes neither row",
    ).toEqual({
      model: `${from}/openai/text-embedding-3-small`,
      ...SEEDED_MODEL,
    });

    await testInfo.attach("embed-route-changed-elsewhere", {
      body: await page.getByTestId("embed-route-form").screenshot(),
      contentType: "image/png",
    });

    // A DETOUR, not a dead end: what arrived is on screen, and the second save
    // goes through carrying it.
    await expect(page.getByLabel("Endpoint", { exact: true })).toHaveValue(
      REWRITTEN.base_url,
    );
    await expect(
      page.getByLabel("Key variable name", { exact: true }),
    ).toHaveValue(REWRITTEN.key_env_var);
    await page.getByTestId("embed-route-save").click();
    await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

    const rows = await providerRows(page);
    expect(
      rows.find((r) => r.provider_id === to)?.setting,
      "the second save keeps the values the refusal put on screen",
    ).toEqual(REWRITTEN);
    expect(
      rows.find((r) => r.provider_id === from)?.setting,
      "the provider the route left must be untouched",
    ).toEqual(SEEDED_PROVIDER);
    expect((await embedModelRow(page))?.setting).toEqual({
      model,
      ...SEEDED_MODEL,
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

  test("a FAILED read closes the form that would erase the row", async ({
    page,
    browserErrors,
  }, testInfo) => {
    browserErrors.expect(
      /^Failed to load resource: the server responded with a status of 500 \(Internal Server Error\)$/,
    );
    test.skip(
      testInfo.project.name !== WRITER_PROJECT,
      `the canonical ${ALGO_ID} row is shared; one project writes it`,
    );
    // The third oracle's other half. The carrying tests above prove a save
    // KEEPS the leaves it read; this one proves the case where there is nothing
    // to read. The form's own five fields can rebuild a whole row, so an
    // enabled form over a failed read is a one-click erase of everything
    // declared through MCP, TOML or the algo-models panel.
    const errors = collectBrowserErrors(page, { withSource: true });
    const providerId = freshProviderId(testInfo);
    const model = `${providerId}/openai/text-embedding-3-small`;
    const before = await embedModelRow(page);

    // Seeded through `page.request`, which is an APIRequestContext and so is
    // NOT subject to the page route installed below — the seeding and the
    // verification reach the real backend while the PAGE's read fails.
    liveProviders.add(providerId);
    const seeded: readonly (readonly [string, unknown])[] = [
      [
        `${ORIGIN}/provider_settings`,
        { provider_id: providerId, setting: SEEDED_PROVIDER, updated_at: 0 },
      ],
      [
        `${ORIGIN}/model_settings`,
        {
          algo_id: ALGO_ID,
          setting: { model, ...SEEDED_MODEL },
          updated_at: 0,
        },
      ],
    ];
    for (const [url, data] of seeded) {
      const response = await page.request.post(url, { data });
      expect(response.status(), await response.text()).toBe(204);
    }

    // Fail the READ only. A POST is left alone deliberately: the claim is that
    // no write is ever ATTEMPTED, and a route that also blocked writes would
    // assert that by construction instead of observing it.
    const failRead = async (route: Route) => {
      if (route.request().method() !== "GET") return route.continue();
      return route.fulfill({ status: 500, body: "provider_settings is down" });
    };
    await page.route("**/provider_settings", failRead);

    await openPanel(page);
    await expect(page.getByTestId("embed-route-load-error")).toBeVisible();
    await expect(
      page.getByTestId("embed-route-edit"),
      "a form opened over a failed read rebuilds the row from its own fields",
    ).toBeDisabled();
    await expect(page.getByTestId("embed-route-form")).toHaveCount(0);

    // Read the surface, not just its state: an error that offers no way out is
    // a dead end (HYLLA.md Rule Zero).
    await testInfo.attach("embed-route-load-error", {
      body: await page.getByTestId("embed-route-panel").screenshot(),
      contentType: "image/png",
    });

    // POSITIVE CONTROL on the disable, in two directions. The rows still carry
    // every leaf, so nothing was written while the button was off; and the
    // button comes BACK once the read succeeds, so `toBeDisabled` above is the
    // failed read rather than a panel that never finished rendering.
    await page.unroute("**/provider_settings", failRead);
    await page.getByTestId("embed-route-retry").click();
    await expect(page.getByTestId("embed-route-load-error")).toHaveCount(0);
    await expect(page.getByTestId("embed-route-edit")).toBeEnabled();

    const stored = (await providerRows(page)).find(
      (r) => r.provider_id === providerId,
    );
    expect(
      stored?.setting,
      "no row may be rewritten while the route could not be read",
    ).toEqual(SEEDED_PROVIDER);
    expect((await embedModelRow(page))?.setting).toEqual({
      model,
      ...SEEDED_MODEL,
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
    // The 500 this test provokes is logged by Chromium as a failed resource
    // load; nothing else may appear.
    const unexpected = unexpectedErrors(errors, /\b500\b/);
    expect(unexpected, unexpected.join("\n")).toHaveLength(0);
  });
});
