import { expect, test } from "@playwright/test";

import { collectBrowserErrors } from "./console-collectors";
import { noticesUndeclared } from "./tauri-shell-bridge";

/**
 * FE0e smoke suite — proves the e2e harness talks to a REAL backend, never a
 * fixture/mock stand-in (HYLLA.md §9: FE QA ≠ pass without a live-backend
 * Playwright run). Backend addr overridable via HYLLA_FE_API_ADDR so a
 * dead-port run can demonstrate loud failure without touching the shared
 * devserver other units depend on.
 */
const BACKEND_ADDR = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const GRAPH_HEAD_URL = `http://${BACKEND_ADDR}/graph_head`;

test.describe("backend liveness", () => {
  test("graph_head responds with a populated corpus", async ({
    request,
  }, testInfo) => {
    // APIRequestContext is viewport-agnostic — running this HTTP-only check
    // under all 3 device projects is pure duplication with zero added
    // coverage. Run once (project order is stable within a config) so CI
    // output isn't 3x noise for a check that doesn't vary by viewport.
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "backend liveness is viewport-agnostic — runs once, not per-viewport",
    );

    // No try/catch swallow: a connection-refused/timeout here throws and
    // fails the test loudly — never silently degrades to fixture data.
    const res = await request.get(GRAPH_HEAD_URL);
    expect(res.ok(), `graph_head unreachable at ${GRAPH_HEAD_URL}`).toBe(true);

    const body = (await res.json()) as { node_count: number };
    expect(body.node_count).toBeGreaterThan(0);
  });
});

test.describe("app shell", () => {
  test("loads with zero console errors", async ({ page }) => {
    // The app is a Tauri webview client — main.tsx/ThemeProvider/terminal
    // session hooks call window.__TAURI_INTERNALS__ unconditionally on
    // mount. A bare Chromium tab has no Tauri IPC bridge, so without a stub
    // every mount throws. Install the same minimal mock Tauri's own test
    // docs recommend (@tauri-apps/api/mocks: mockWindows + mockIPC) via
    // addInitScript so it's live before any page script runs — this proves
    // the REST-facing app shell renders cleanly, it does not paper over
    // real bugs (still page-context JS, no app source touched).
    await page.addInitScript((notices) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__?: Record<string, unknown>;
        __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
      };
      w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
        w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
      w.__TAURI_INTERNALS__.metadata = {
        currentWindow: { label: "main" },
        currentWebview: { windowLabel: "main", label: "main" },
      };
      const callbacks = new Map<number, (data: unknown) => unknown>();
      // An app store's entries are always an array; a flat `null` breaks the
      // iteration in the spaces and settings stores on mount.
      w.__TAURI_INTERNALS__.invoke = async (cmd: string) => {
        switch (cmd) {
          case "hylla_app_store_entries":
            return [];
          // The main window's trust prompt polls this; none pending here.
          case "hylla_trust_requests":
            return [];
          // The main window's notices poll reads this; no row declared here.
          case "hylla_notices_get":
            return notices;
          // The bell reads the notices the desktop keeps; none kept here.
          case "hylla_bell_list":
            return [];
          // This page starts no shell (`pty_open` answers null), so the
          // terminal service holds none.
          case "pty_sessions":
            return [];
          // No project is open, and this page opens none.
          case "hylla_open_project":
            return { project: null };
          case "hylla_open_project_set":
            throw { error: "this page opens no project", choose_project: true };
          default:
            return null;
        }
      };
      w.__TAURI_INTERNALS__.transformCallback = (
        callback?: (data: unknown) => unknown,
        once = false,
      ) => {
        const id = Math.floor(Math.random() * 2 ** 31);
        callbacks.set(id, (data: unknown) => {
          if (once) callbacks.delete(id);
          return callback?.(data);
        });
        return id;
      };
      w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
        callbacks.delete(id);
      w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
        callbacks.get(id)?.(data);
      w.__TAURI_INTERNALS__.callbacks = callbacks;
      w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
    }, noticesUndeclared());

    const consoleErrors = collectBrowserErrors(page);

    await page.goto("/");
    // Settle past the goto load event before snapshotting console state —
    // late post-mount async Tauri-effect errors (store IPC, launchDir seed)
    // land after 'load' and would otherwise escape the assertion window.
    await page.waitForLoadState("networkidle");
    await expect(page.locator("#root")).toBeAttached();
    // Prove real content painted, not just an empty mount point — an
    // uncaught render-path exception can leave #root attached but empty.
    await expect(page.locator("#root")).not.toBeEmpty();

    // Error surfaces must be asserted in the DOM, not just via console: a
    // caught async/hook error rendered as an in-app alert would pass a
    // console-only check while still being a genuine failure (HYLLA.md §9).
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);

    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
