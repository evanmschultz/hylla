import type { Page, TestInfo } from "@playwright/test";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { expect, test } from "./strict-page";

/**
 * FE4c — prompt-templates settings e2e. Locks the PromptTemplatesSection CRUD +
 * CodeMirror editor at ALL THREE viewports against the LIVE devserver D2
 * `/prompt` routes (GET / POST / DELETE) at 127.0.0.1:4952 — never a
 * binding-less build (HYLLA.md §9).
 *
 * THE KEY IS THREE AXES — PROFILE × node-TYPE × ACTION (DL-253). A mutation
 * carrying only two of them lands on whichever row the backend defaults to, so
 * the profile is asserted VISIBLE on the row, IMMUTABLE on edit, and CARRIED by
 * every write; the last test proves a non-default edit leaves `default` alone.
 *
 * Acceptance:
 *   (1) create a template for a node-TYPE × ACTION → row listed + a `Settings`
 *       source badge; the upsert PERSISTS across a full page RELOAD; edit
 *       round-trips the EXACT template bytes (verified through the live backend);
 *       delete removes the row.
 *   (2) NO UI path offers a generic fallback (no "default"/"fallback" affordance).
 *   (3) an invalid form surfaces an inline `[role="alert"]` +
 *       `[data-tone="error"]` on EACH of the three axes and fires ZERO
 *       `/prompt` POST; 0 console errors.
 *   (4) two spellings of one profile that NFC maps together are ONE row: the
 *       decomposed one cannot mint a second row nor overwrite the first.
 *   (5) the empty state renders, names the three axes, and keeps its detail
 *       behind a keyboard-operable disclosure.
 *   (6) a profile name the FE deliberately does not judge, and the backend
 *       refuses, lands its TYPED error in the inline form alert and writes
 *       nothing.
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

const BACKEND = BACKEND_ADDR;
const SETTINGS_URL = "/settings.html?tab=prompts";
const ACTION = "summarize";
/**
 * The shipped component the section prefills — the same literal it restates.
 * `the prefilled profile is a component the backend holds` pins it to what the
 * live backend actually stores.
 */
const DEFAULT_GROUP = "default";

/**
 * Creates one described prompt component on the live backend. A body is
 * written only into a component that exists, so every case that writes under
 * a name of its own creates it first.
 */
async function createComponent(page: Page, name: string): Promise<void> {
  const res = await page.request.fetch(`http://${BACKEND}/prompt_group`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    data: { name, description: "E2E prompts." },
  });
  expect(res.status(), `create component ${name}`).toBe(204);
}

/** Installs a CORS passthrough (+ DELETE/OPTIONS) for the devserver. */
async function allowCors(page: Page): Promise<void> {
  await page.route(backendRoute(), async (route) => {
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
    await route.fulfill({
      response: res,
      headers: { ...res.headers(), ...cors },
    });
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
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
    w.__TAURI_INTERNALS__.metadata = {
      currentWindow: { label: "settings" },
      currentWebview: { windowLabel: "settings", label: "settings" },
    };
    const base = `http://${backend}`;
    const callbacks = new Map<number, (data: unknown) => unknown>();
    w.__TAURI_INTERNALS__.invoke = async (
      cmd: string,
      payload?: Record<string, unknown>,
    ) => {
      switch (cmd) {
        // Bridge the three prompt commands to the real D2 routes (live backend).
        case "hylla_prompt_list":
          // Un-scoped by design: the editor enumerates the whole registry.
          return (await fetch(`${base}/prompt`)).json();
        case "hylla_prompt_upsert": {
          const res = await fetch(`${base}/prompt`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              prompt_group: payload?.promptGroup,
              node_type: payload?.nodeType,
              action: payload?.action,
              template: payload?.template,
            }),
          });
          // A STRING carrying the error's DISPLAY TEXT, never an `Error` and
          // never the JSON envelope: `hylla_prompt_upsert` is
          // `Result<(), String>` (`settings_cmds.rs` — `e.to_string()`), so
          // Tauri rejects with the bare sentence and `tauriInvoke` keeps it.
          // Rejecting with an `Error` takes the generic `invoke … failed`
          // branch; rejecting with the raw body puts a wire envelope in front
          // of a user. Neither is what the shipped desktop app does.
          if (!res.ok) {
            const raw = await res.text();
            let detail = raw;
            try {
              const parsed: unknown = JSON.parse(raw);
              if (
                parsed !== null &&
                typeof parsed === "object" &&
                typeof (parsed as { error?: unknown }).error === "string"
              ) {
                detail = (parsed as { error: string }).error;
              }
            } catch {
              // Not JSON — the devserver already answered in plain text.
            }
            throw detail;
          }
          return null;
        }
        case "hylla_prompt_delete": {
          const qs = new URLSearchParams({
            prompt_group: String(payload?.promptGroup),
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
    w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
      callbacks.delete(id);
    w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
      callbacks.get(id)?.(data);
    w.__TAURI_INTERNALS__.callbacks = callbacks;
    w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
  }, BACKEND);
}

/** Unique never-pre-existing node_type, keyed by viewport + time + random. */
function freshNodeType(info: TestInfo): string {
  return `e2e-${info.project.name}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
}

/** Mirrors the UI's collision-proof compound-key projection for row test ids. */
function promptTestIdKey(
  promptGroup: string,
  nodeType: string,
  action: string,
): string {
  return encodeURIComponent(JSON.stringify([promptGroup, nodeType, action]));
}

/** Reads one template's stored bytes straight from the live backend (no DOM). */
async function backendTemplate(
  page: Page,
  promptGroup: string,
  nodeType: string,
  action: string,
): Promise<string | undefined> {
  const rows = (await (
    await page.request.fetch(`http://${BACKEND}/prompt`)
  ).json()) as {
    prompt_group: string;
    node_type: string;
    action: string;
    template: string;
  }[];
  return rows.find(
    (r) =>
      r.prompt_group === promptGroup &&
      r.node_type === nodeType &&
      r.action === action,
  )?.template;
}

/** Opens the prompts settings tab and waits for the section to mount. */
async function openPrompts(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("prompts-section")).toBeVisible({
    timeout: 30_000,
  });
}

/**
 * Keys this run created — deleted in teardown so no row leaks. The GROUP is
 * part of the identity: a teardown keyed on two axes would leave every
 * non-default row behind, which is the same blindness the section had.
 */
const createdKeys = new Set<string>();

/** Encodes/decodes a created row's full three-axis identity for teardown. */
function createdKey(promptGroup: string, nodeType: string): string {
  return JSON.stringify([promptGroup, nodeType]);
}

test.describe("prompt templates settings (live devserver, 3 viewports)", () => {
  test.beforeEach(async ({ page }) => {
    await allowCors(page);
    await installTauriMock(page);
  });

  test.afterEach(async ({ page }) => {
    for (const encoded of createdKeys) {
      const [promptGroup, nodeType] = JSON.parse(encoded) as [string, string];
      const qs = new URLSearchParams({
        prompt_group: promptGroup,
        node_type: nodeType,
        action: ACTION,
      });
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
    const consoleErrors = collectBrowserErrors(page);
    await openPrompts(page);

    const nodeType = freshNodeType(testInfo);
    createdKeys.add(createdKey(DEFAULT_GROUP, nodeType));
    const rowKey = promptTestIdKey(DEFAULT_GROUP, nodeType, ACTION);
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
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.getByTestId(`prompt-source-${rowKey}`)).toHaveText(
      "Settings",
    );
    // The profile is VISIBLE on the row, not merely carried on the wire.
    await expect(page.getByTestId(`prompt-group-${rowKey}`)).toHaveText(
      DEFAULT_GROUP,
    );
    // Byte-exact through the live backend.
    expect(await backendTemplate(page, DEFAULT_GROUP, nodeType, ACTION)).toBe(
      v1,
    );

    // DURABILITY: a full reload re-reads the backend — survives only if persisted.
    await page.reload();
    await expect(page.getByTestId("prompts-section")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({
      timeout: 10_000,
    });

    // Edit round-trip: reopen shows the EXACT stored bytes, change, save.
    await page.getByTestId(`prompt-edit-${rowKey}`).click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    await expect(
      page.getByTestId("prompt-field-template").locator(".cm-content"),
    ).toHaveText(v1);
    // Key axes immutable on edit (upsert-on-key) — the profile included.
    await expect(page.getByTestId("prompt-field-prompt_group")).toBeDisabled();
    await expect(page.getByTestId("prompt-field-node_type")).toBeDisabled();
    const cm2 = page
      .getByTestId("prompt-field-template")
      .locator(".cm-content");
    await cm2.click();
    await cm2.fill(v2);
    await page.getByTestId("prompt-save").click();
    await expect(page.getByTestId("prompt-form")).toHaveCount(0);
    expect(await backendTemplate(page, DEFAULT_GROUP, nodeType, ACTION)).toBe(
      v2,
    );

    // Delete removes it.
    await page.getByTestId(`prompt-delete-${rowKey}`).click();
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toHaveCount(0, {
      timeout: 10_000,
    });
    createdKeys.delete(createdKey(DEFAULT_GROUP, nodeType));
    expect(
      await backendTemplate(page, DEFAULT_GROUP, nodeType, ACTION),
    ).toBeUndefined();

    await page.screenshot({
      path: `.playwright-mcp/fe4c-crud-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (2): NO generic-fallback affordance anywhere in the section.
  test("offers no generic-fallback affordance", async ({ page }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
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
    const fallbackCtl = page.getByRole("button", {
      name: /fallback|use default|default template/i,
    });
    await expect(fallbackCtl).toHaveCount(0);
    const fallbackLink = page.getByRole("link", {
      name: /fallback|use default|default template/i,
    });
    await expect(fallbackLink).toHaveCount(0);

    // Frame the FORM, not the list above it: the profile field is the surface
    // under test and a top-of-page capture never reaches it.
    await page
      .getByTestId("prompt-field-prompt_group")
      .scrollIntoViewIfNeeded();
    await page.screenshot({
      path: `.playwright-mcp/fe4c-no-fallback-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (3): invalid form (empty key) → inline [role="alert"] +
  // [data-tone="error"], with ZERO /prompt POST fired.
  //
  // ALL THREE axes, each reached in turn. The profile branch is unreachable
  // while the field keeps its prefill, so a submit that leaves it alone always
  // trips the node-type branch and the profile branch is never executed — it is
  // cleared here first, and the axes are then filled back one at a time so each
  // refusal is the one under test.
  test("invalid form surfaces an alert and fires no request", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/prompt"))
        upsertPosts += 1;
    });

    await openPrompts(page);
    await page.getByTestId("prompt-new").click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();

    const alert = page.getByTestId("prompt-error");

    // Profile cleared → the profile branch answers.
    await page.getByTestId("prompt-field-prompt_group").fill("");
    await page.getByTestId("prompt-save").click();
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("Profile is required.");

    // Whitespace is not a profile either — the backend trims it away, so a
    // space-only field names no group and must refuse on the same branch.
    await page.getByTestId("prompt-field-prompt_group").fill("   ");
    await page.getByTestId("prompt-save").click();
    await expect(alert).toContainText("Profile is required.");

    // Profile restored → the next missing axis answers, then the last.
    await page.getByTestId("prompt-field-prompt_group").fill(DEFAULT_GROUP);
    await page.getByTestId("prompt-save").click();
    await expect(alert).toContainText("Node type is required.");

    await page.getByTestId("prompt-field-node_type").fill("e2e-never-saved");
    await page.getByTestId("prompt-save").click();
    await expect(alert).toContainText("Action is required.");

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
    const consoleErrors = collectBrowserErrors(page);
    await openPrompts(page);

    const nodeType = freshNodeType(testInfo);
    const group = `${nodeType}-profile`;
    await createComponent(page, group);
    createdKeys.add(createdKey(group, nodeType));
    const tpl = "HTTP-leg {{node}} — verbatim.  <no-fallback>";

    const result = await page.evaluate(
      async ({ base, grp, nt, action, template }) => {
        // Vite dev serves the source module; force the http transport so the
        // `httpRequest` leg (not the Tauri `invoke` leg) is the code under test.
        // The URL is browser-resolved, so it is held in a variable the compiler
        // cannot resolve on disk and typed from the source module instead.
        const clientUrl: string = "/src/lib/hylla/client.ts";
        const mod = (await import(
          clientUrl
        )) as typeof import("@/lib/hylla/client");
        const c = mod.createHyllaClient({
          transport: { kind: "http", baseUrl: base },
        });
        await c.promptUpsert(grp, nt, action, template);
        const list = (await c.promptList()) as {
          prompt_group: string;
          node_type: string;
          action: string;
          template: string;
        }[];
        const after = list.find(
          (r) =>
            r.prompt_group === grp && r.node_type === nt && r.action === action,
        );
        await c.promptDelete(grp, nt, action);
        const list2 = (await c.promptList()) as {
          prompt_group: string;
          node_type: string;
          action: string;
        }[];
        const gone = !list2.some(
          (r) =>
            r.prompt_group === grp && r.node_type === nt && r.action === action,
        );
        return { stored: after?.template, gone };
      },
      {
        base: `http://${BACKEND}`,
        grp: group,
        nt: nodeType,
        action: ACTION,
        template: tpl,
      },
    );

    // Byte-exact through the real HTTP client leg; delete truly removed the row.
    expect(result.stored).toBe(tpl);
    expect(result.gone).toBe(true);
    createdKeys.delete(createdKey(group, nodeType));
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Collision guard: a NEW draft whose (node_type, action) already exists must
  // fail loud (no silent clobber) — inline alert + ZERO write request.
  test("new draft on an existing key fails loud without clobbering", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/prompt"))
        upsertPosts += 1;
    });

    const nodeType = freshNodeType(testInfo);
    createdKeys.add(createdKey(DEFAULT_GROUP, nodeType));
    const rowKey = promptTestIdKey(DEFAULT_GROUP, nodeType, ACTION);
    // Seed one row straight through the live backend, then reload the list.
    await page.request.fetch(`http://${BACKEND}/prompt`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      data: {
        prompt_group: DEFAULT_GROUP,
        node_type: nodeType,
        action: ACTION,
        template: "original",
      },
    });
    await openPrompts(page);
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({
      timeout: 10_000,
    });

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
    expect(await backendTemplate(page, DEFAULT_GROUP, nodeType, ACTION)).toBe(
      "original",
    );
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // THE PROFILE-AXIS REGRESSION. Two rows share (node_type, action) and differ
  // ONLY by profile. Editing the non-default row through the UI must rewrite
  // THAT row and leave the default row byte-identical. A two-axis mutation key
  // sends the save to the default row instead — the user's edit lands somewhere
  // they were not looking, and BOTH assertions below catch it.
  test("editing a non-default profile leaves the default row untouched", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);

    const nodeType = freshNodeType(testInfo);
    const group = `${nodeType}-math-books`;
    await createComponent(page, group);
    createdKeys.add(createdKey(DEFAULT_GROUP, nodeType));
    createdKeys.add(createdKey(group, nodeType));

    const defaultBody = "DEFAULT BODY — must survive verbatim.";
    const groupBody = "PROFILE BODY — the row under edit.";
    const edited = "PROFILE BODY, REVISED — only this row may change.";

    // Seed both rows through the live backend so neither depends on the UI.
    for (const [g, body] of [
      [DEFAULT_GROUP, defaultBody],
      [group, groupBody],
    ] as const) {
      await page.request.fetch(`http://${BACKEND}/prompt`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        data: {
          prompt_group: g,
          node_type: nodeType,
          action: ACTION,
          template: body,
        },
      });
    }

    await openPrompts(page);
    const groupRowKey = promptTestIdKey(group, nodeType, ACTION);
    const defaultRowKey = promptTestIdKey(DEFAULT_GROUP, nodeType, ACTION);

    // Both rows are REACHABLE and DISTINGUISHABLE: a list that cannot tell them
    // apart cannot be clicked accurately in the first place.
    await expect(page.getByTestId(`prompt-row-${groupRowKey}`)).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.getByTestId(`prompt-row-${defaultRowKey}`)).toBeVisible();
    await expect(page.getByTestId(`prompt-group-${groupRowKey}`)).toHaveText(
      group,
    );

    // Edit the NON-DEFAULT row and save.
    await page.getByTestId(`prompt-edit-${groupRowKey}`).click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    await expect(page.getByTestId("prompt-field-prompt_group")).toHaveValue(
      group,
    );
    const cm = page.getByTestId("prompt-field-template").locator(".cm-content");
    await expect(cm).toHaveText(groupBody);
    await cm.click();
    await cm.fill(edited);
    await page.getByTestId("prompt-save").click();
    await expect(page.getByTestId("prompt-form")).toHaveCount(0);

    // The edited row took the new bytes...
    expect(await backendTemplate(page, group, nodeType, ACTION)).toBe(edited);
    // ...and the default row was NEVER written. This is the silent data loss.
    expect(await backendTemplate(page, DEFAULT_GROUP, nodeType, ACTION)).toBe(
      defaultBody,
    );

    await page.screenshot({
      path: `.playwright-mcp/fe4c-profile-axis-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // THE NORMALIZATION CLOBBER. `ProfileName::parse` NFC-normalizes, so `café`
  // typed composed and typed decomposed are ONE row to the backend. A UI that
  // compares raw strings sees TWO, lets the "new" draft through, and the upsert
  // lands on the existing row's key and replaces its body — the profile-axis
  // data loss above, surviving one layer up. macOS hands text back decomposed,
  // so this is the ordinary path, not a pathological one.
  test("a decomposed spelling of an existing profile cannot clobber it", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/prompt"))
        upsertPosts += 1;
    });

    const nodeType = freshNodeType(testInfo);
    // Same profile, two encodings: U+00E9, and `e` + U+0301. NFC maps the
    // second onto the first; nothing else about them differs.
    const composed = `${nodeType}-caf\u{e9}`;
    const decomposed = `${nodeType}-cafe\u{301}`;
    expect(decomposed.normalize("NFC")).toBe(composed);
    expect(decomposed).not.toBe(composed);
    await createComponent(page, composed);
    createdKeys.add(createdKey(composed, nodeType));

    const original = "ORIGINAL BODY — a second spelling must not replace this.";
    await page.request.fetch(`http://${BACKEND}/prompt`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      data: {
        prompt_group: composed,
        node_type: nodeType,
        action: ACTION,
        template: original,
      },
    });

    await openPrompts(page);
    const rowKey = promptTestIdKey(composed, nodeType, ACTION);
    await expect(page.getByTestId(`prompt-row-${rowKey}`)).toBeVisible({
      timeout: 10_000,
    });

    // A NEW draft naming the same profile in the other encoding.
    await page.getByTestId("prompt-new").click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    await page.getByTestId("prompt-field-prompt_group").fill(decomposed);
    await page.getByTestId("prompt-field-node_type").fill(nodeType);
    await page.getByTestId("prompt-field-action").fill(ACTION);
    const cm = page.getByTestId("prompt-field-template").locator(".cm-content");
    await cm.click();
    await cm.fill("CLOBBER — must never reach the backend.");
    await page.getByTestId("prompt-save").click();

    // Refused loudly, before the wire.
    const alert = page.getByTestId("prompt-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    expect(
      upsertPosts,
      "a normalization-equal key must issue zero /prompt POST",
    ).toBe(0);
    // And the stored bytes are the ones seeded.
    expect(await backendTemplate(page, composed, nodeType, ACTION)).toBe(
      original,
    );
    // Still ONE row: the decomposed spelling minted nothing.
    expect(
      await backendTemplate(page, decomposed, nodeType, ACTION),
    ).toBeUndefined();

    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // DRIFT LOCK on the section's `DEFAULT_GROUP` literal. The backend picks no
  // component for a caller who names none: a write carrying NO profile is
  // refused and stores nothing. So the form's prefill is only honest if it
  // names a component the backend actually holds bodies under.
  test("the prefilled profile is a component the backend holds", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    const nodeType = freshNodeType(testInfo);

    // No `prompt_group` on the wire at all — refused, never defaulted.
    const refused = await page.request.fetch(`http://${BACKEND}/prompt`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      data: {
        node_type: nodeType,
        action: ACTION,
        template: "unnamed-profile",
      },
    });
    expect(refused.status(), "a write naming no profile").toBe(400);
    const rows = (await (
      await page.request.fetch(`http://${BACKEND}/prompt`)
    ).json()) as { prompt_group: string; node_type: string; action: string }[];
    expect(
      rows.some((r) => r.node_type === nodeType),
      "a write naming no profile stored a row",
    ).toBe(false);
    expect(
      rows.some((r) => r.prompt_group === DEFAULT_GROUP),
      "the UI's prefilled profile names no component the backend holds",
    ).toBe(true);

    await openPrompts(page);
    await page.getByTestId("prompt-new").click();
    await expect(page.getByTestId("prompt-field-prompt_group")).toHaveValue(
      DEFAULT_GROUP,
    );

    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // THE BACKEND'S REFUSAL REACHES THE FORM. `profileIdentity` deliberately
  // restates the backend's NORMALISATION and not its REFUSAL — which names are
  // too invisible to key a profile is storage's ruling — so the FE lets a name
  // through that `ProfileName::parse` rejects. That claim is only honest if the
  // typed error actually lands in the inline alert.
  //
  // U+200B is the discriminator: it is `Default_Ignorable`, so the backend
  // refuses it, and it is NOT `White_Space` on either runtime, so the FE's own
  // "Profile is required." branch does NOT fire — a name that tripped the
  // client-side guard would prove nothing about the backend's error path.
  test("a name only the backend refuses surfaces its typed error", async ({
    page,
    browserErrors,
  }, testInfo) => {
    browserErrors.expect(
      /^Failed to load resource: the server responded with a status of 400 \(Bad Request\)$/,
    );
    const consoleErrors = collectBrowserErrors(page);
    const nodeType = freshNodeType(testInfo);

    await openPrompts(page);
    await page.getByTestId("prompt-new").click();
    await page.getByTestId("prompt-field-prompt_group").fill("​");
    await page.getByTestId("prompt-field-node_type").fill(nodeType);
    await page.getByTestId("prompt-field-action").fill(ACTION);
    await page.getByTestId("prompt-save").click();

    const alert = page.getByTestId("prompt-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    // The BACKEND's wording, not a client-side restatement: the FE never judges
    // visibility, so this text can only have come from `ProfileName::parse`.
    await expect(alert).toContainText("refuses as invisible");
    await expect(alert).not.toContainText("Profile is required.");

    // Nothing was written under any spelling of the refused name.
    expect(
      await backendTemplate(page, "​", nodeType, ACTION),
      "a refused profile must persist no row",
    ).toBeUndefined();

    await page.screenshot({
      path: `.playwright-mcp/fe4c-backend-refusal-${testInfo.project.name}.png`,
      fullPage: true,
    });
    // This case PROVOKES a 400, and Chromium logs every failed resource load as
    // a console error, so zero is the wrong bar here. Asserting the exact set
    // is stronger than dropping the check: an unhandled rejection or a React
    // error added alongside it still fails.
    expect(consoleErrors, consoleErrors.join("\n")).toEqual([
      "Failed to load resource: the server responded with a status of 400 (Bad Request)",
    ]);
  });

  // THE EMPTY STATE. It is the first thing a user with no registry sees, and it
  // is the only place the fail-loud rule is explained before something breaks.
  //
  // The zero rows are supplied at the TRANSPORT, in the real wire shape: the
  // settings.db is shared and mutable and other specs write rows into it in
  // parallel, so it can never be empty on demand. Everything asserted below —
  // the copy, the three axes, the disclosure, the roles — is the component's.
  test("the empty state names the three axes and explains the stop", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    await page.route(backendRoute("\\/prompt(\\?|$)"), async (route) => {
      if (route.request().method() !== "GET") {
        await route.fallback();
        return;
      }
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: "[]",
        headers: { "access-control-allow-origin": "*" },
      });
    });

    await openPrompts(page);
    const empty = page.getByTestId("prompt-empty");
    await expect(empty).toBeVisible({ timeout: 10_000 });

    // The three axes are three lines, each naming what it is (RULE ZERO).
    const axes = empty.locator("ul li");
    await expect(axes).toHaveCount(3);
    await expect(axes.nth(0)).toContainText("Profile");
    await expect(axes.nth(1)).toContainText("Node type");
    await expect(axes.nth(2)).toContainText("Action");
    // MARKED, not three loose lines. Tailwind's preflight resets every list to
    // no marker, so the three axes render as free-floating sentences unless the
    // reset is overridden — the marker is what makes them scan as a set.
    await expect(axes.first()).toHaveCSS("list-style-type", "disc");
    // The consequence, stated once and up front.
    await expect(empty).toContainText("Miss any one and the run stops.");

    // Detail on request, collapsed by default — never a wall of text first.
    // VISIBILITY, not text: a folded body stays in the DOM, so `toContainText`
    // reads it either way and would pass over a fold that never collapsed.
    const why = empty.getByTestId("prompt-empty-why");
    const detail = why.locator("p");
    const bar = why.locator("[data-fold-bar]");
    const press = why.locator("[data-fold-press]");
    await expect(bar).toBeVisible();
    await expect(bar).toHaveText("Why it stops instead of guessing");
    await expect(detail).toBeHidden();
    // Its words open it, not only its arrow (DL-564).
    await pressOn(page, why.getByText("Why it stops instead of guessing"));
    await expect(detail).toBeVisible();
    await expect(detail).toContainText("Nothing falls back.");

    // Reachable and operable from the keyboard alone. The Enter also sets the
    // keyboard modality, which is what makes `:focus-visible` match below.
    await press.focus();
    await page.keyboard.press("Enter");
    await expect(detail).toBeHidden();
    // The bar's one button is the size of all of it, so its ring goes round the
    // whole bar.
    await expect(press).not.toHaveCSS("outline-style", "none");
    expect(await press.boundingBox()).toEqual(await bar.boundingBox());

    // No fallback affordance hides in the empty state either.
    await expect(
      empty.getByRole("button", { name: /use default|fallback/i }),
    ).toHaveCount(0);

    // The next action is IN the empty state, not only in the page header.
    const cta = empty.getByTestId("prompt-empty-new");
    await expect(cta).toBeVisible();

    await page.screenshot({
      path: `.playwright-mcp/fe4c-empty-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // …and it is the real one: it opens the create form.
    await cta.click();
    await expect(page.getByTestId("prompt-form")).toBeVisible();
    await expect(page.getByTestId("prompt-field-prompt_group")).toHaveValue(
      DEFAULT_GROUP,
    );

    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
