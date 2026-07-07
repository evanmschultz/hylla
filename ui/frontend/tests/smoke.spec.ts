import { test, expect } from '@playwright/test';

// Milestone 1.5 smoke: every product route renders its shell with the
// expected heading + the sidebar marks the matching item selected.
//
// Live-backend invariant: this suite runs against the Hylla Wails dev
// AssetServer at http://localhost:34917 where window.go.main.App.* IPC
// bindings are injected against the live Go host. Pointing Playwright at the
// bare Astro standalone (the `frontend:dev:serverUrl` port from `ui/wails.json`)
// is forbidden — `window.go.main.App.*` IPC bindings are absent there
// and the suite false-passes on static heading checks. See
// docs/wails-e2e-playwright-best-practices-2026-05-22.md §2 + §11.2.
//
// Port 34917 is Hylla-specific (set via `wails dev -devserver localhost:34917`
// in magefile.go UiDev) — Wails' factory default 34115 collides with the
// dev's Tillsyn desktop app on the same machine. Hylla coexists by binding
// 34917 indefinitely.
//
// No stub / mock of window.go is permitted here; the IPC assertion in the
// dashboard test plus the visible-error guard in every test prove the bridge
// is live and the UI is not rendering an error pill that console.error
// silently swallows (SolidJS createResource failure mode).

test('dashboard route renders Hylla shell with 6 sidebar items', async ({ page }) => {
  await page.goto('/');
  await page.waitForLoadState('domcontentloaded');

  await expect(page.locator('main h1')).toContainText('Hylla');

  const sidebar = page.locator('aside.stil-shell-sidebar');
  await expect(sidebar).toBeVisible();

  const sidebarItems = sidebar.locator('nav.sidebar-nav ul > li');
  await expect(sidebarItems).toHaveCount(6);

  // Dashboard item is the selected one on /
  await expect(
    sidebar.locator('a.sidebar-item[aria-current="page"]'),
  ).toContainText('Dashboard');

  // Real IPC proof: invoke window.go.main.App.Ping() against the live Go
  // host. Asserts the deterministic sentinel from ui/main.go App.Ping —
  // a stub or missing bridge fails loudly here.
  const pong = await page.evaluate(async () => {
    const w = window as unknown as {
      go?: { main?: { App?: { Ping?: () => Promise<string> | string } } };
    };
    const ping = w.go?.main?.App?.Ping;
    if (typeof ping !== 'function') {
      return null;
    }
    return await ping();
  });
  expect(pong).toBe('pong from hylla wails host');

  // Visible-error guard: SolidJS createResource swallows thrown errors and
  // can render an error pill while console.error stays clean. Per
  // methodology §11.2, query for visible error elements directly. Use
  // toBeHidden({ timeout }) — toHaveCount(0) is non-retrying and false-passes
  // on late-rendering error pills.
  await expect(
    page.locator('[role="alert"], [data-tone="error"]'),
  ).toBeHidden({ timeout: 2000 });
});

const routes: ReadonlyArray<{
  path: string;
  heading: string;
  sidebarLabel: string;
}> = [
  { path: '/artifacts/', heading: 'Artifacts', sidebarLabel: 'Artifacts' },
  { path: '/graphs/', heading: 'Graphs', sidebarLabel: 'Graphs' },
  { path: '/search/', heading: 'Search', sidebarLabel: 'Search' },
  { path: '/ingestion/', heading: 'Ingestion Runs', sidebarLabel: 'Ingestion' },
  { path: '/settings/', heading: 'Settings', sidebarLabel: 'Settings' },
];

for (const route of routes) {
  test(`route ${route.path} renders heading + matching sidebar selection`, async ({ page }) => {
    await page.goto(route.path);

    await expect(page.locator('main h1')).toContainText(route.heading);

    const sidebar = page.locator('aside.stil-shell-sidebar');
    await expect(sidebar).toBeVisible();
    await expect(sidebar.locator('nav.sidebar-nav ul > li')).toHaveCount(6);

    const selected = sidebar.locator('a.sidebar-item[aria-current="page"]');
    await expect(selected).toHaveCount(1);
    await expect(selected).toContainText(route.sidebarLabel);

    // Visible-error guard: see dashboard test for rationale.
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toBeHidden({ timeout: 2000 });
  });
}
