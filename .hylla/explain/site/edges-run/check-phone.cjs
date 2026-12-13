// Run against the repository's explainer server so the shared Appearance control is present.
const assert = require('node:assert/strict');
const {chromium} = require('../../../../app/node_modules/@playwright/test');

async function check(browser, width, height, origin) {
  const page = await browser.newPage({viewport: {width, height}, reducedMotion: 'reduce'});
  try {
    await page.goto(`${origin}/edges-run/`);
    const local = require('node:fs').readFileSync(require('node:path').join(__dirname,'index.html'),'utf8');
    const served = await page.locator('style,script').allTextContents();
    for (const match of local.matchAll(/<(style|script)\b[^>]*>([\s\S]*?)<\/\1>/g)) {
      assert.ok(served.includes(match[2]), 'Served page differs from the local player, style or content');
    }
    const runs = page.locator('.run');
    assert.equal(await runs.count(), 5);
    const failures = [];
    for (let i = 0; i < 5; i++) {
      await runs.nth(i).focus();
      await page.keyboard.press('Enter');
      const next = page.getByRole('button', {name: 'Next', exact: true});
      // Use the controls as a reader would. Never scroll the result into view for the check.
      while (await next.isEnabled()) {
        await next.click();
        const issue = await page.evaluate(() => {
          const drawing = document.querySelector('.drawing svg').getBoundingClientRect();
          const readout = document.querySelector('.fx-v').getBoundingClientRect();
          const stage = document.querySelector('.stage').getBoundingClientRect();
          const top = Math.max(0, stage.top, document.querySelector('.top').getBoundingClientRect().bottom);
          const bottom = Math.min(innerHeight, stage.bottom, document.querySelector('.player').getBoundingClientRect().top);
          const fits = box => box.top >= top - 1 && box.bottom <= bottom + 1 && box.left >= -1 && box.right <= innerWidth + 1;
          return [!fits(drawing) && 'drawing', !fits(readout) && 'readout', document.documentElement.scrollWidth !== innerWidth && 'page width'].filter(Boolean).join(', ');
        });
        if (issue) failures.push(`run ${i+1}, ${await page.locator('.p-count').innerText()}: ${issue}`);
      }
      await page.keyboard.press('Escape');
    }
    return failures.map(s => `${width}×${height}: ${s}`);
  } finally { await page.close(); }
}
(async () => {
  const url = new URL(process.argv[2]);
  assert.equal(url.hostname, '127.0.0.1');
  const browser = await chromium.launch({headless: true});
  try {
    const issues = [];
    for (const [w,h] of [[844,390],[390,844]]) issues.push(...await check(browser,w,h,url.origin));
    assert.equal(issues.length, 0, issues.join('\n'));
    console.log('All five runs show the drawing and change after Next, without scrolling, at both phone sizes.');
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
