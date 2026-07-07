/**
 * nav-graph.spec.ts — navigation + graph-usability e2e for the FE navigation slice.
 *
 * Targets the live Wails AssetServer at http://localhost:34917 (playwright.config
 * baseURL) where window.go.main.App.* bindings drive the graph.
 *
 * Data-tolerance: these assertions fully verify against the real DGraph-backed
 * host (artifacts + graph nodes present) AND pass cleanly against the seeded
 * `fake` storage adapter, which returns an empty corpus (no artifacts / no
 * nodes). The href-encoding + <a> semantics of the artifact cards are verified
 * authoritatively and deterministically in tests/components/ArtifactList.vitest.tsx
 * with fixture data; here we verify the live navigation wiring end-to-end when
 * data exists, and the graceful empty states when it does not.
 *
 * Coverage:
 *   1. Artifact-card link nav: cards are real <a> deep-links to
 *      /graphs/?artifact=&branch=; clicking navigates and GraphShell renders the
 *      preselected scope. (Verified when artifacts exist; empty state asserted
 *      otherwise.)
 *   2. Corpus-concepts entry: the "Corpus concepts" button loads the reserved
 *      __corpus__/concepts scope and renders either the concept canvas (full) or
 *      the friendly empty state (empty) — never an error alert.
 *
 * All routes use the trailing-slash form required by Astro trailingSlash:'always'.
 */

import { expect, test } from "@playwright/test";

/**
 * warmUp mirrors ipc-live.spec's preflight: astro dev compiles routes on demand
 * and the Wails runtime (window.go bindings) can race a cold direct route hit.
 * Landing on "/" first and waiting for the bridge guarantees deterministic
 * binding availability before navigating to the route under test.
 */
async function warmUp(page: import("@playwright/test").Page): Promise<void> {
  await page.goto("/", { waitUntil: "domcontentloaded" });
  await page.waitForFunction(() => !!(window as any).go?.main?.App, null, {
    timeout: 30000,
  });
}

test.describe("Artifacts → Graph deep-link navigation", () => {
  test("artifact cards are <a> deep-links to the graph scope (nav wired end-to-end)", async ({
    page,
  }) => {
    await warmUp(page);
    await page.goto("/artifacts/", { waitUntil: "networkidle" });
    await page.waitForSelector('[data-testid="artifact-list"][data-state="ready"]', {
      timeout: 15000,
    });

    const links = page.locator("[data-artifact-link]");
    const count = await links.count();

    if (count === 0) {
      // Seeded/empty backend: no cards to link — assert the graceful empty state
      // and no error surface. (Full link verification lives in the vitest.)
      await expect(page.getByText(/No artifacts/i)).toBeVisible();
      await expect(
        page.locator('[role="alert"], [data-tone="error"]'),
      ).toBeHidden({ timeout: 2000 });
      return;
    }

    const firstLink = links.first();
    await expect(firstLink).toBeVisible();

    // Real anchor semantics (keyboard reachable without extra JS).
    const tag = await firstLink.evaluate((el) => el.tagName.toLowerCase());
    expect(tag).toBe("a");

    const href = await firstLink.getAttribute("href");
    expect(href, "artifact link href").toBeTruthy();
    expect(href!).toContain("/graphs/?");
    expect(href!).toContain("artifact=");
    expect(href!).toContain("branch=");

    const query = new URL(href!, "http://localhost").searchParams;
    const artifact = query.get("artifact");
    const branch = query.get("branch");
    expect(artifact).toBeTruthy();
    expect(branch).toBeTruthy();

    await firstLink.click();

    // Landed on /graphs/ carrying the same scope in the URL (GraphShell reads it).
    await page.waitForURL(/\/graphs\/\?/, { timeout: 15000 });
    const landed = new URL(page.url()).searchParams;
    expect(landed.get("artifact")).toBe(artifact);
    expect(landed.get("branch")).toBe(branch);

    // GraphShell mounted the canvas for the preselected scope, no error surface.
    await page.waitForSelector("[data-graph-canvas]", {
      state: "attached",
      timeout: 20000,
    });
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toBeHidden({ timeout: 2000 });
  });
});

test.describe("Corpus concepts entry", () => {
  test("Corpus concepts button loads the __corpus__ scope (full or empty, never error)", async ({
    page,
  }) => {
    await warmUp(page);
    await page.goto("/graphs/", { waitUntil: "networkidle" });

    // GraphShell toolbar hydrates regardless of graph data.
    const corpusBtn = page.locator("[data-corpus-concepts]");
    await expect(corpusBtn).toBeVisible({ timeout: 15000 });
    await expect(corpusBtn).toHaveAttribute("aria-pressed", "false");

    await corpusBtn.click();

    // Pressed state reflects the active corpus scope.
    await expect(corpusBtn).toHaveAttribute("aria-pressed", "true");

    // The corpus scope resolves to EITHER a populated concept canvas OR the
    // friendly empty state — both are valid; an error alert is not.
    await page.waitForFunction(
      () =>
        document.querySelector("[data-graph-canvas] svg") !== null ||
        document.querySelector("[data-corpus-empty]") !== null ||
        document.querySelector(".graph-canvas-empty") !== null,
      null,
      { timeout: 15000 },
    );

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toBeHidden({ timeout: 2000 });
  });
});
