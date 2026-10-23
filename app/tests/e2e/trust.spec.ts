import type { Page, TestInfo } from "@playwright/test";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { expect, test } from "./strict-page";
import { installTauriShellBridge, TRUST_ROUTES } from "./tauri-shell-bridge";

/**
 * The GDD trust prompt on the main window, at all three viewports, against the
 * LIVE devserver's settings.db (`/trust_requests`, `/trust_set`, `/trust_list`).
 *
 * A GDD leg an agent drives through MCP runs in another process; when it meets
 * a path with no trust decision it is refused and records a request
 * (`crates/hylla-mcp` tests prove that half). This spec records the same
 * request over HTTP and proves what the owner sees and what each answer
 * persists:
 *   (1) a request raises exactly one dialog naming the path in plain words;
 *   (2) Trust folder persists `trusted`, clears the request, and stays quiet
 *       across a RELOAD;
 *   (3) Don't trust persists `denied`;
 *   (4) Not now persists nothing and clears the request.
 *
 * ISOLATION: the request table is shared by every spec on the backend, so each
 * test pins its page to its OWN request — the real `/trust_requests` answer,
 * filtered to this test's unique path — and never sees a parallel run's.
 */

const BACKEND = `http://${BACKEND_ADDR}`;

function freshPath(info: TestInfo, tag: string): string {
  return `/tmp/hylla-gdd-trust-${info.project.name}-${tag}-${Date.now()}-${Math.floor(
    Math.random() * 1e6,
  )}`;
}

/** Records `path` as a refused GDD target, then opens the main window on it alone. */
async function openWithRequest(page: Page, path: string): Promise<void> {
  const res = await page.request.post(`${BACKEND}/trust_requests`, {
    data: { path, kind: "repo" },
  });
  expect(res.status(), await res.text()).toBe(204);
  await page.route(backendRoute("/trust_requests"), async (route) => {
    if (route.request().method() !== "GET") {
      await route.continue();
      return;
    }
    const real = await route.fetch();
    const rows = (await real.json()) as { path: string }[];
    await route.fulfill({
      response: real,
      json: rows.filter((r) => r.path === path),
    });
  });
  await installTauriShellBridge(page, BACKEND_ADDR, TRUST_ROUTES);
  await page.goto("/");
}

async function pending(page: Page): Promise<string[]> {
  const res = await page.request.get(`${BACKEND}/trust_requests`);
  return ((await res.json()) as { path: string }[]).map((r) => r.path);
}

async function decisionOf(page: Page, path: string): Promise<string | null> {
  const res = await page.request.get(`${BACKEND}/trust_list`);
  const rows = (await res.json()) as { path: string; decision: string }[];
  return rows.find((r) => r.path === path)?.decision ?? null;
}

/** Paths this run persisted a decision for; removed after. */
const decided = new Set<string>();

test.describe("GDD trust prompt (live devserver, 3 viewports)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    for (const p of decided) {
      // Best effort: a transport failure in teardown must not fail the test.
      await page.request
        .post(`${BACKEND}/trust_revoke`, { data: { path: p } })
        .catch(() => undefined);
    }
    decided.clear();
  });

  test("a refused path raises one dialog that names it in plain words", async ({
    page,
  }, testInfo) => {
    const path = freshPath(testInfo, "ask");
    await openWithRequest(page, path);

    const dialog = page.getByRole("dialog");
    await expect(dialog).toHaveCount(1, { timeout: 15_000 });
    await expect(dialog).toContainText("Trust this folder?");
    await expect(dialog).toContainText("An agent wants to edit files here.");
    await expect(page.getByTestId("trust-path")).toHaveText(path);
    await expect(page.getByTestId("trust-kind")).toHaveText("repo");
    for (const id of ["trust-later", "trust-deny", "trust-folder"]) {
      await expect(page.getByTestId(id)).toBeVisible();
    }
    await page.screenshot({
      path: `.playwright-mcp/gdd-trust-dialog-${testInfo.project.name}.png`,
    });

    await page.getByTestId("trust-later").click();
    await expect(dialog).toHaveCount(0);
  });

  test("Trust folder persists, clears the request, and stays quiet after a reload", async ({
    page,
  }, testInfo) => {
    const path = freshPath(testInfo, "trust");
    decided.add(path);
    await openWithRequest(page, path);

    await page.getByTestId("trust-folder").click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect.poll(() => decisionOf(page, path)).toBe("trusted");
    expect(await pending(page)).not.toContain(path);

    await page.reload();
    await expect(page.locator("#root")).not.toBeEmpty();
    // Two polls' worth: a request still pending would have reopened it.
    await page.waitForTimeout(3500);
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });

  test("Don't trust persists denied", async ({ page }, testInfo) => {
    const path = freshPath(testInfo, "deny");
    decided.add(path);
    await openWithRequest(page, path);

    await page.getByTestId("trust-deny").click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect.poll(() => decisionOf(page, path)).toBe("denied");
    expect(await pending(page)).not.toContain(path);
  });

  test("Not now persists nothing and clears the request", async ({
    page,
  }, testInfo) => {
    const path = freshPath(testInfo, "later");
    await openWithRequest(page, path);

    await page.getByTestId("trust-later").click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect.poll(() => pending(page)).not.toContain(path);
    expect(await decisionOf(page, path)).toBeNull();
  });
});
