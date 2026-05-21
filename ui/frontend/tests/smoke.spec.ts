import { test, expect, type Page } from '@playwright/test';

// Milestone 1.5 smoke: every product route renders its shell with the
// expected heading + the sidebar marks the matching item selected.
// window.go.main.App.Ping is stubbed so any future client-side code
// touching the wails bridge does not throw during static preview.

async function stubWailsBridge(page: Page): Promise<void> {
  await page.addInitScript(() => {
    (window as unknown as { go: unknown }).go = {
      main: {
        App: {
          Ping: async () => 'pong from playwright stub',
        },
      },
    };
  });
}

test('dashboard route renders Hylla shell with 6 sidebar items', async ({ page }) => {
  await stubWailsBridge(page);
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
});

const routes: ReadonlyArray<{
  path: string;
  heading: string;
  sidebarLabel: string;
}> = [
  { path: '/artifacts', heading: 'Artifacts', sidebarLabel: 'Artifacts' },
  { path: '/graphs', heading: 'Graphs', sidebarLabel: 'Graphs' },
  { path: '/search', heading: 'Search', sidebarLabel: 'Search' },
  { path: '/ingestion', heading: 'Ingestion Runs', sidebarLabel: 'Ingestion' },
  { path: '/settings', heading: 'Settings', sidebarLabel: 'Settings' },
];

for (const route of routes) {
  test(`route ${route.path} renders heading + matching sidebar selection`, async ({ page }) => {
    await stubWailsBridge(page);
    await page.goto(route.path);

    await expect(page.locator('main h1')).toContainText(route.heading);

    const sidebar = page.locator('aside.stil-shell-sidebar');
    await expect(sidebar).toBeVisible();
    await expect(sidebar.locator('nav.sidebar-nav ul > li')).toHaveCount(6);

    const selected = sidebar.locator('a.sidebar-item[aria-current="page"]');
    await expect(selected).toHaveCount(1);
    await expect(selected).toContainText(route.sidebarLabel);
  });
}
