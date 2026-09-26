/**
 * Look at the graph HUD, at every breakpoint, against a LIVE devserver.
 *
 * Not a spec and not part of any tier: it exists because the HUD is
 * bottom-anchored under a `fixed` artifact picker, so a row added to it can
 * silently push an older row out of sight — a thing no assertion in the tier
 * measures and only a screenshot plus a geometry read can catch.
 *
 * Usage: `node tests/e2e/hud-look.mjs <out-prefix>` with :1420 and :4952 up.
 */
import { chromium } from "@playwright/test";

const URL =
  "http://localhost:1420/graph.html?artifact_id=graph-e2e-growth&branch=main";
const OUT = process.argv[2] ?? "/tmp/hud";

const viewports = [
  { name: "mobile-375x667", width: 375, height: 667 },
  { name: "tablet-768x1024", width: 768, height: 1024 },
  { name: "desktop-1280x800", width: 1280, height: 800 },
];

const browser = await chromium.launch();
for (const vp of viewports) {
  const page = await browser.newPage({
    viewport: { width: vp.width, height: vp.height },
  });
  await page.goto(URL);
  await page.getByTestId("graph-hud").waitFor({ timeout: 60_000 });
  await page
    .getByTestId("graph-data-summary")
    .filter({ hasText: /renderer: ready(?![\w-])/ })
    .waitFor({ timeout: 60_000 });
  await page.waitForTimeout(3000);

  const measure = async () =>
    page.evaluate(() => {
      const hud = document.querySelector('[data-testid="graph-hud"]');
      const pick = document.querySelector('[data-testid="artifact-pane"]');
      const details = hud?.querySelector("details");
      const box = (el) => (el ? el.getBoundingClientRect() : null);
      const h = box(hud);
      const p = box(pick);
      return {
        hudText: hud ? hud.innerText.replace(/\n+/g, " | ") : null,
        hudTop: h ? Math.round(h.top) : null,
        hudBottom: h ? Math.round(h.bottom) : null,
        pickerBottom: p ? Math.round(p.bottom) : null,
        pickerVisible: p ? p.width > 0 && p.height > 0 : false,
        clearance: h && p ? Math.round(h.top - p.bottom) : null,
        detailsOpen: details ? details.open : null,
      };
    });

  const closed = await measure();
  await page.evaluate(() => {
    const d = document
      .querySelector('[data-testid="graph-hud"]')
      ?.querySelector("details");
    if (d) d.open = true;
  });
  const open = await measure();
  await page.screenshot({ path: `${OUT}-${vp.name}-open.png` });
  await page.evaluate(() => {
    const d = document
      .querySelector('[data-testid="graph-hud"]')
      ?.querySelector("details");
    if (d) d.open = false;
  });
  await page.screenshot({ path: `${OUT}-${vp.name}-closed.png` });
  console.log(`=== ${vp.name}`);
  console.log("  closed", JSON.stringify(closed));
  console.log("  open  ", JSON.stringify(open));
  await page.close();
}
await browser.close();
