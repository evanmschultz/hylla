import type { Page, TestInfo } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";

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
 *       Covered TWICE, because the two refusals are different branches: an
 *       empty form stops at the NAME predicate and never reaches the seed.
 *   (3) 0 console errors, per viewport.
 *   (4) EMBEDDED SPACE: an `argv` element containing a space round-trips as
 *       THREE elements, never four — the textarea is newline-delimited exactly
 *       so a space cannot shell-split an argument (DL-168).
 *
 * SCHEMA v11 (D2β): the profile is `name` + `argv[]`; the pre-v11
 * `prefix`/`cmd`/`headless_cmd`/`args` split is a CLEAN BREAK, no alias — so
 * the REQUIRED fields here are
 * `harness-field-{name,config_dir,argv,mcp_seed}`. The seed is declared, never
 * defaulted: a compiled-in default would be isolation policy Hylla may not own,
 * so a create form that omits it is refused CLIENT-side and fires no request.
 *
 * SHELL MOCK: the settings window is a Tauri webview — `main.tsx` /
 * ThemeProvider / preferences store call `window.__TAURI_INTERNALS__`
 * unconditionally on mount, so a bare Chromium tab would throw. We install the
 * same minimal mock the smoke suite uses (Tauri's own recommended
 * `mockIPC`-style stub) and EXTEND its `invoke` to PROXY the three
 * `hylla_harness_*` commands to real `fetch` calls against the live devserver —
 * so the test still exercises the REAL backend + settings.db persistence, just
 * bridged through the IPC seam the shipped app uses (the client's Tauri leg).
 * Every bridged arm FAILS THE WAY ITS COMMAND FAILS — a mock more forgiving
 * than production is a fake oracle that passes where the real app would raise.
 *
 * ISOLATION: each run invents a UNIQUE profile NAME (viewport + time + random)
 * so the parallel viewport runs never collide on the shared settings.db;
 * `afterEach` deletes every created name so no row is left behind.
 *
 * NO CORS SHIM: the devserver stamps `access-control-allow-*` natively
 * (`devserver.rs` `dev_cors`, DL-27/DL-118), so a `page.route` passthrough
 * would only add a failure mode between the browser and the real backend.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const SETTINGS_URL = "/settings.html?tab=harness";

/**
 * A seed the WHOLE path accepts, not merely one that clears the client guard:
 * a JSON object whose `mcpServers` is an object (`HarnessSection.tsx`
 * `isSeedObject`), carrying NO `env` table anywhere — `hylla-settings`
 * `reject_env_values` walks the whole tree and refuses the write by NAME if one
 * appears, which would make the persistence assertions below unreachable.
 */
const SEED = { mcpServers: {} };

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
        // Bridge the three harness commands to the real D2 routes (live backend).
        case "hylla_harness_list": {
          const res = await fetch(`${base}/harness`);
          // Rejects with a STRING because the IPC boundary carries the
          // command's `Err(String)` and nothing else — `transport.ts` keeps a
          // string cause verbatim and replaces any other shape with a generic
          // message, which would hide the very cause this arm exists to carry.
          // Resolving on a non-2xx hands the error BODY to `harnessList` as
          // rows, and the real status dies as `rows.map is not a function`.
          if (!res.ok) throw `${res.status} ${await res.text()}`;
          return res.json();
        }
        case "hylla_harness_upsert": {
          const res = await fetch(`${base}/harness`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(payload?.profile),
          });
          // Rejects with a STRING because the IPC boundary carries the
          // command's `Err(String)` and nothing else — `transport.ts` keeps a
          // string cause verbatim and replaces any other shape with a generic
          // message, which would hide the very cause this arm exists to carry.
          if (!res.ok) throw `${res.status} ${await res.text()}`;
          return null;
        }
        case "hylla_harness_delete": {
          const res = await fetch(
            `${base}/harness?name=${encodeURIComponent(String(payload?.name))}`,
            { method: "DELETE" },
          );
          // The real command is `Result<bool, String>`: an ABSENT row is
          // `Ok(false)` (devserver 404), any storage failure is `Err` and makes
          // invoke REJECT. A mock resolving on failure is more forgiving than
          // production and blinds the suite to a failed delete.
          if (res.status === 404) return false;
          // Rejects with a STRING because the IPC boundary carries the
          // command's `Err(String)` and nothing else — `transport.ts` keeps a
          // string cause verbatim and replaces any other shape with a generic
          // message, which would hide the very cause this arm exists to carry.
          if (!res.ok) throw `${res.status} ${await res.text()}`;
          return true;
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

/** Unique never-pre-existing profile NAME, keyed by viewport + time + random. */
function freshName(info: TestInfo): string {
  return `e2e-${info.project.name}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
}

/** `<w>x<h>` of the live viewport — names the retained per-breakpoint artifact. */
function viewportTag(page: Page): string {
  const v = page.viewportSize();
  if (!v) throw new Error("headless run has no viewport size");
  return `${v.width}x${v.height}`;
}

/**
 * Error surfaces INSIDE the harness section only. Scoped deliberately: the
 * settings SHELL renders its own `[role="alert"]` ("Theme authority
 * unavailable") because this suite's stub Tauri store returns an empty
 * theme-authority snapshot — a mock artifact of `ThemeProvider.tsx:322`, not a
 * harness defect, and out of this droplet's scope.
 */
function harnessAlerts(page: Page) {
  return page
    .getByTestId("harness-section")
    .locator('[role="alert"], [data-tone="error"]');
}

/** Opens the harness settings tab and waits for the section to mount. */
async function openHarness(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("harness-section")).toBeVisible({
    timeout: 30_000,
  });
}

/** Profile names this run created — deleted in teardown so no row leaks. */
const createdNames = new Set<string>();

test.describe("harness profiles settings (live devserver, 3 viewports)", () => {
  test.beforeEach(async ({ page }) => {
    await installTauriMock(page);
  });

  test.afterEach(async ({ page }) => {
    for (const name of createdNames) {
      await page.request
        .fetch(`http://${BACKEND}/harness?name=${encodeURIComponent(name)}`, {
          method: "DELETE",
        })
        .catch(() => undefined);
    }
    createdNames.clear();
  });

  // Acceptance (1a): the default-seeded profiles render.
  test("lists the default-seeded harness profiles", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    await openHarness(page);

    for (const name of ["claude", "codex", "omp"]) {
      await expect(page.getByTestId(`harness-row-${name}`)).toBeVisible({
        timeout: 10_000,
      });
    }
    // Error SURFACE, not console alone: a healthy load renders no alert.
    await expect(harnessAlerts(page)).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe4b-list-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (1b) + (4): an upsert PERSISTS across a full page reload with an
  // argv element containing a SPACE intact as ONE element; then delete removes
  // the row.
  test("upsert persists across reload and delete removes", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    await openHarness(page);

    const name = freshName(testInfo);
    // The space in argv[2] is the whole point: 3 elements in, 3 elements out.
    const ARGV = ["claude", "-p", "two words"];
    createdNames.add(name);

    await page.getByTestId("harness-new").click();
    await expect(page.getByTestId("harness-form")).toBeVisible();
    await page.getByTestId("harness-field-name").fill(name);
    await page.getByTestId("harness-field-config_dir").fill("cfg");
    await page.getByTestId("harness-field-argv").fill(ARGV.join("\n"));
    await page.getByTestId("harness-field-mcp_seed").fill(JSON.stringify(SEED));
    await page.getByTestId("harness-save").click();

    // Row appears (list refetched from the live backend after the write).
    const row = page.getByTestId(`harness-row-${name}`);
    await expect(row).toBeVisible({ timeout: 10_000 });

    // DURABILITY: a full reload re-reads the backend — the row can only survive
    // if the POST actually persisted to settings.db.
    await page.reload();
    await expect(page.getByTestId("harness-section")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId(`harness-row-${name}`)).toBeVisible({
      timeout: 10_000,
    });

    // EMBEDDED SPACE (acceptance 4) — at the BACKEND: exactly 3 elements, never
    // 4. A 4th ("two"/"words") would mean something shell-split the argument.
    const listed: Array<{
      name: string;
      argv: string[];
      mcp_seed: unknown;
    }> = await (await page.request.fetch(`http://${BACKEND}/harness`)).json();
    const stored = listed.find((p) => p.name === name);
    expect(stored?.argv).toEqual(ARGV);
    // The seed is a REQUIRED declaration, so a row that came back seedless
    // would mean the write dropped it — a durability failure the row's mere
    // presence cannot see.
    expect(stored?.mcp_seed).toEqual(SEED);

    // …and at the UI: the newline-delimited textarea re-renders 3 LINES.
    await page.getByTestId(`harness-edit-${name}`).click();
    const argvText = await page.getByTestId("harness-field-argv").inputValue();
    expect(argvText.split("\n")).toEqual(ARGV);
    await page.getByTestId("harness-cancel").click();

    // Delete removes it (list refetched from the live backend after the write).
    await page.getByTestId(`harness-delete-${name}`).click();
    // The two outcomes RACE each other inside ONE poll rather than being
    // ordered: asserting emptiness at a single instant passes at t≈0, before
    // the awaited invoke can have rejected, so it is no barrier and the run
    // decays to a bare row-count mismatch that hides the cause.
    //
    // The alert is THROWN, not returned: `expect.poll` propagates a callback
    // throw immediately and never retries it, so a failed write surfaces its
    // real status and body on the sample it appears — deterministically, with
    // no timed wait, which would only make the race slower.
    //
    // Reaching 0 therefore also witnesses ZERO alert at a moment the delete has
    // DEMONSTRABLY completed, covering the whole CRUD path (delete is last).
    await expect
      .poll(
        async () => {
          const alerts = (await harnessAlerts(page).allInnerTexts()).join(
            " | ",
          );
          if (alerts !== "") throw new Error(`harness alert raised: ${alerts}`);
          return await page.getByTestId(`harness-row-${name}`).count();
        },
        { timeout: 10_000 },
      )
      .toBe(0);
    createdNames.delete(name);
    // Retained per-breakpoint evidence (HYLLA.md §9 — a claim without an
    // artifact is not a measurement).
    await page.screenshot({
      path: `.playwright-mcp/d2b-5-${viewportTag(page)}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Acceptance (2): an invalid form (empty required name) → inline
  // [role="alert"] AND [data-tone="error"], with ZERO /harness POST fired.
  test("invalid form surfaces an alert and fires no request", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/harness"))
        upsertPosts += 1;
    });

    await openHarness(page);
    await page.getByTestId("harness-new").click();
    await expect(page.getByTestId("harness-form")).toBeVisible();
    // Submit with an empty name (+ empty argv) → client-side validate rejects.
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

  // Acceptance (2), the SEED branch: an otherwise-complete form with NO seed is
  // refused client-side. Distinct from the empty-form case above, which stops at
  // the name predicate and never reaches the seed — so only this test can go red
  // if the seed requirement is dropped, and it does so by observing the RENDERED
  // refusal rather than a console line.
  test("a form missing only the MCP seed is refused and fires no request", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    let upsertPosts = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/harness"))
        upsertPosts += 1;
    });

    await openHarness(page);

    const name = freshName(testInfo);
    // Registered for teardown: if the guard ever regresses the POST lands, and
    // the row must not outlive the run that proved the regression.
    createdNames.add(name);

    await page.getByTestId("harness-new").click();
    await expect(page.getByTestId("harness-form")).toBeVisible();
    await page.getByTestId("harness-field-name").fill(name);
    await page.getByTestId("harness-field-config_dir").fill("cfg");
    await page.getByTestId("harness-field-argv").fill("claude\n-p");
    // mcp_seed deliberately untouched — the ONE unmet predicate.
    await page.getByTestId("harness-save").click();

    const alert = page.getByTestId("harness-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    // The SEED refusal specifically, not whichever predicate happened to fire.
    await expect(alert).toContainText("MCP seed is required");
    expect(upsertPosts, "a seedless submit must issue zero /harness POST").toBe(
      0,
    );
    // The form is still open on the unsaved draft, so no row was created.
    await expect(page.getByTestId(`harness-row-${name}`)).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe4b-seedless-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // A non-2xx list read reaches the alert as the STATUS AND BODY the backend
  // sent. A resolving arm hands that body to `harnessList` as rows instead, and
  // the real cause is replaced by a downstream type error.
  test("a failed list read surfaces the backend status and body", async ({
    page,
    browserErrors,
  }) => {
    browserErrors.expect(
      /^Failed to load resource: the server responded with a status of 500 \(Internal Server Error\)$/,
    );
    const MARKER = "ecr57-routed-list-failure";
    let routeHits = 0;
    await page.route(
      `http://${BACKEND}/harness`,
      async (route) => {
        routeHits += 1;
        await route.fulfill({
          status: 500,
          // The devserver stamps CORS natively; a fulfilled response must too,
          // or the browser rejects it before `fetch` can observe the status.
          headers: {
            "content-type": "application/json",
            "access-control-allow-origin": "*",
          },
          body: JSON.stringify({ error: MARKER }),
        });
      },
      { times: 1 },
    );

    await openHarness(page);

    const alert = page.getByTestId("harness-load-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("500");
    await expect(alert).toContainText(MARKER);
    // The type error the resolving arm produced — its absence is the fix.
    await expect(alert).not.toContainText("rows.map");
    // A route that never matched would leave a HEALTHY list, and this test
    // would then be measuring nothing.
    expect(routeHits, "the 500 route must have been taken").toBe(1);
  });
});
