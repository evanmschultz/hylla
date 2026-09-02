import { expect, test, type Page, type TestInfo } from "@playwright/test";

/**
 * FE4c — prompt-templates settings e2e. Locks the PromptTemplatesSection CRUD +
 * CodeMirror editor at ALL THREE viewports against the LIVE devserver D2
 * `/prompt` routes (GET / POST / DELETE) at 127.0.0.1:4952 — never a
 * binding-less build (HYLLA.md §9).
 *
 * Acceptance:
 *   (1) create a template for a node-TYPE × ACTION → row listed + a `Settings`
 *       source badge; the upsert PERSISTS across a full page RELOAD; edit
 *       round-trips the EXACT template bytes (verified through the live backend);
 *       delete removes the row.
 *   (2) NO UI path offers a generic fallback (no "default"/"fallback" affordance).
 *   (3) an invalid form (empty key) surfaces an inline `[role="alert"]` +
 *       `[data-tone="error"]` and fires ZERO `/prompt` POST; 0 console errors.
 *
 * SHELL MOCK: the settings window is a Tauri webview (`window.__TAURI_INTERNALS__`
 * required on mount). We install the same minimal mock the harness suite uses and
 * EXTEND its `invoke` to PROXY the `hylla_prompt_*` commands to real `fetch`
 * calls — so the test exercises the REAL backend + settings.db persistence,
 * bridged through the IPC seam the shipped app uses (the client's Tauri leg).
 *
 * ISOLATION: each run invents a UNIQUE node_type (viewport + time + random) so
 * parallel viewport runs never collide on the shared settings.db; `afterEach`
 * deletes every created key so no row leaks.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const SETTINGS_URL = "/settings.html?tab=prompts";
const ACTION = "summarize";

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
 * prompt commands to the live devserver. Mirrors the harness suite's store/window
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
        // Bridge the three prompt commands to the real D2 routes (live backend).
        case "hylla_prompt_list":
          return (await fetch(`${base}/prompt`)).json();
        case "hylla_prompt_upsert": {
          const res = await fetch(`${base}/prompt`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              node_type: payload?.nodeType,
              action: payload?.action,
              template: payload?.template,
            }),
          });
          if (!res.ok) throw new Error(`${res.status} ${await res.text()}`);
          return null;
        }
        case "hylla_prompt_delete": {
          const qs = new URLSearchParams({
            node_type: String(payload?.nodeType),
            action: String(payload?.action),
          });
          const res = await fetch(`${base}/prompt?${qs}`, { method: "DELETE" });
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

/** Unique never-pre-existing node_type, keyed by viewport + time + random. */
function freshNodeType(info: TestInfo): string {
  return `e2e-${info.project.name}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
}

/** Mirrors the UI's collision-proof compound-key projection for row test ids. */
function promptTestIdKey(nodeType: string, action: string): string {
  return encodeURIComponent(JSON.stringify([nodeType, action]));
}

/** Reads one template's stored bytes straight from the live backend (no DOM). */
async function backendTemplate(
  page: Page,
  nodeType: string,
  action: string,
): Promise<string | undefined> {
  const rows = (await (
    await page.request.fetch(`http://${BACKEND}/prompt`)
  ).json()) as { node_type: string; action: string; template: string }[];
  return rows.find((r) => r.node_type === nodeType && r.action === action)?.template;
}

/** Opens the prompts settings tab and waits for the section to mount. */
async function openPrompts(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("prompts-section")).toBeVisible({ timeout: 30_000 });
}

/** Keys this run created — deleted in teardown so no row leaks. */
const createdKeys = new Set<string>();

test.describe("prompt templates settings (live devserver, 3 viewports)", () => {
  test.beforeEach(async ({ page }) => {
    await allowCors(page);
    await installTauriMock(page);
  });

  test.afterEach(async ({ page }) => {
    for (const nodeType of createdKeys) {
      const qs = new URLSearchParams({ node_type: nodeType, action: ACTION });
      await page.request
        .fetch(`http://${BACKEND}/prompt?${qs}`, { method: "DELETE" })
        .catch(() => undefined);
    }
    createdKeys.clear();
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  // Acceptance (1): create → listed + Settings badge; persists across reload;
  // edit round-trips EXACT bytes; delete removes.
  test("create persists, edit round-trips exact bytes, delete removes", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await openPrompts(page);

    const nodeType = freshNodeType(testInfo);
    createdKeys.add(nodeType);
    const rowKey = promptTestIdKey(nodeType, ACTION);
    // Byte-exact fixture: leading/trailing spaces + punctuation + a fenced token
    // that must round-trip verbatim (no trim, no fallback substitution).
    const v1 = "Summarize {{node}} — grounded.  <no-fallback>";
    const v2 = "REVISED: {{node}} :: strict, per type×action.  ";

    // Create.
    await page.getByTestId("prompt-new").click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    await page.getByTestId("prompt-field-node_type").fill(nodeType);
    await page.getByTestId("prompt-field-action").fill(ACTION);
    const cm = page.getByTestId("prompt-field-template").locator(".cm-content");
    await cm.click();
    await cm.fill(v1);
    await page.getByTestId("prompt-save").click();

    // Row appears with the Settings source badge (DL-10 M0 loud-shadow).
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId(`prompt-source-${rowKey}`)).toHaveText("Settings");
    // Byte-exact through the live backend.
    expect(await backendTemplate(page, nodeType, ACTION)).toBe(v1);

    // DURABILITY: a full reload re-reads the backend — survives only if persisted.
    await page.reload();
    await expect(page.getByTestId("prompts-section")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({ timeout: 10_000 });

    // Edit round-trip: reopen shows the EXACT stored bytes, change, save.
    await page.getByTestId(`prompt-edit-${rowKey}`).click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    await expect(page.getByTestId("prompt-field-template").locator(".cm-content")).toHaveText(v1);
    // Key halves immutable on edit (upsert-on-key).
    await expect(page.getByTestId("prompt-field-node_type")).toBeDisabled();
    const cm2 = page.getByTestId("prompt-field-template").locator(".cm-content");
    await cm2.click();
    await cm2.fill(v2);
    await page.getByTestId("prompt-save").click();
    await expect(page.getByTestId("prompt-form")).toHaveCount(0);
    expect(await backendTemplate(page, nodeType, ACTION)).toBe(v2);

    // Delete removes it.
    await page.getByTestId(`prompt-delete-${rowKey}`).click();
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toHaveCount(0, { timeout: 10_000 });
    createdKeys.delete(nodeType);
    expect(await backendTemplate(page, nodeType, ACTION)).toBeUndefined();

    await page.screenshot({
      path: `.playwright-mcp/fe4c-crud-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (2): NO generic-fallback affordance anywhere in the section.
  test("offers no generic-fallback affordance", async ({ page }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await openPrompts(page);
    // Open the create form so every interactive control is mounted.
    await page.getByTestId("prompt-new").click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();

    // A11y: the CM6 template editor carries an accessible name (label wired via
    // `aria-labelledby` — the contenteditable can't be an `htmlFor` target).
    await expect(
      page.getByTestId("prompt-field-template").locator(".cm-content"),
    ).toHaveAttribute("aria-labelledby", "prompt-template-label");

    // No button/link offers a default/fallback template resolution.
    const fallbackCtl = page.getByRole("button", { name: /fallback|use default|default template/i });
    await expect(fallbackCtl).toHaveCount(0);
    const fallbackLink = page.getByRole("link", { name: /fallback|use default|default template/i });
    await expect(fallbackLink).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe4c-no-fallback-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (3): invalid form (empty key) → inline [role="alert"] +
  // [data-tone="error"], with ZERO /prompt POST fired.
  test("invalid form surfaces an alert and fires no request", async ({ page }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/prompt")) upsertPosts += 1;
    });

    await openPrompts(page);
    await page.getByTestId("prompt-new").click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    // Submit with empty node_type + action → client-side validate rejects.
    await page.getByTestId("prompt-save").click();

    const alert = page.getByTestId("prompt-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    // Fail-loud BEFORE any request: the write route was never touched.
    expect(upsertPosts, "invalid submit must issue zero /prompt POST").toBe(0);

    await page.screenshot({
      path: `.playwright-mcp/fe4c-invalid-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (1), HTTP transport leg: the CRUD tests above force the Tauri
  // `invoke` leg (settings shell is Tauri-only — `getCurrentWebviewWindow`), so
  // the client's HTTP leg (`client.ts` promptUpsert/List/Delete via `httpRequest`
  // — the path browser/vite consumers hit) would otherwise go UNEXERCISED. Drive
  // it directly: dynamic-import the REAL client into the page, force the http
  // transport, and round-trip upsert→list→delete against the LIVE devserver.
  test("client HTTP transport leg round-trips against live backend", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await openPrompts(page);

    const nodeType = freshNodeType(testInfo);
    createdKeys.add(nodeType);
    const tpl = "HTTP-leg {{node}} — verbatim.  <no-fallback>";

    const result = await page.evaluate(
      async ({ base, nt, action, template }) => {
        // Vite dev serves the source module; force the http transport so the
        // `httpRequest` leg (not the Tauri `invoke` leg) is the code under test.
        // The URL is browser-resolved, so it is held in a variable the compiler
        // cannot resolve on disk and typed from the source module instead.
        const clientUrl: string = "/src/lib/hylla/client.ts";
        const mod = (await import(clientUrl)) as typeof import("@/lib/hylla/client");
        const c = mod.createHyllaClient({ transport: { kind: "http", baseUrl: base } });
        await c.promptUpsert(nt, action, template);
        const list = (await c.promptList()) as {
          node_type: string;
          action: string;
          template: string;
        }[];
        const after = list.find((r) => r.node_type === nt && r.action === action);
        await c.promptDelete(nt, action);
        const list2 = (await c.promptList()) as { node_type: string; action: string }[];
        const gone = !list2.some((r) => r.node_type === nt && r.action === action);
        return { stored: after?.template, gone };
      },
      { base: `http://${BACKEND}`, nt: nodeType, action: ACTION, template: tpl },
    );

    // Byte-exact through the real HTTP client leg; delete truly removed the row.
    expect(result.stored).toBe(tpl);
    expect(result.gone).toBe(true);
    createdKeys.delete(nodeType);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Collision guard: a NEW draft whose (node_type, action) already exists must
  // fail loud (no silent clobber) — inline alert + ZERO write request.
  test("new draft on an existing key fails loud without clobbering", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/prompt")) upsertPosts += 1;
    });

    const nodeType = freshNodeType(testInfo);
    createdKeys.add(nodeType);
    const rowKey = promptTestIdKey(nodeType, ACTION);
    // Seed one row straight through the live backend, then reload the list.
    await page.request.fetch(`http://${BACKEND}/prompt`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      data: { node_type: nodeType, action: ACTION, template: "original" },
    });
    await openPrompts(page);
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({ timeout: 10_000 });

    // New form, same key → save must be rejected before any POST.
    await page.getByTestId("prompt-new").click();
    await page.getByTestId("prompt-field-node_type").fill(nodeType);
    await page.getByTestId("prompt-field-action").fill(ACTION);
    await page.getByTestId("prompt-save").click();

    const alert = page.getByTestId("prompt-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    expect(upsertPosts, "collision save must issue zero /prompt POST").toBe(0);
    // Stored bytes untouched (no clobber).
    expect(await backendTemplate(page, nodeType, ACTION)).toBe("original");
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
