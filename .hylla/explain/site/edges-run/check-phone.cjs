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
      let before;
      while (true) {
        const frame=await page.locator('.machine').boundingBox();
        if(await page.locator('.phase').nth(0).getAttribute('aria-pressed')==='true')before=frame;
        else if(Math.abs(before.height-frame.height)>1)failures.push(`run ${i+1}: toggle resized frame`);
        const issue = await page.evaluate(() => {
          // Dense frames may extend down the stage. The player never overlays that scroll area.
          const box=document.querySelector('.drawing'),drawing=box.getBoundingClientRect();
          const reachable=box.scrollHeight===box.clientHeight&&box.scrollWidth===box.clientWidth;
          const scroll=document.querySelector('.stage'),limit=scroll.getBoundingClientRect().top+scroll.scrollHeight;
          const heading=document.querySelector('h1').getBoundingClientRect(),lead=document.querySelector('.lead').getBoundingClientRect();
          const readout = document.querySelector('.fx-v').getBoundingClientRect();
          const stage = document.querySelector('.stage').getBoundingClientRect();
          const top = Math.max(0, stage.top, document.querySelector('.top').getBoundingClientRect().bottom);
          const bottom = Math.min(innerHeight, stage.bottom, document.querySelector('.player').getBoundingClientRect().top);
          const fits = box => box.top >= top - 1 && box.bottom <= bottom + 1 && box.left >= -1 && box.right <= innerWidth + 1;
          const lever=document.querySelector('.lever').getBoundingClientRect(), tables=document.querySelector('.tables').getBoundingClientRect(), why=document.querySelector('.why').getBoundingClientRect();
          return [(!reachable||!fits(heading)||!fits(lead)||lead.bottom>lever.top+1)&&'title, lead or scrollable drawing',document.querySelector('.brand .sub').getBoundingClientRect().right>document.querySelector('.tools').getBoundingClientRect().left&&'brand under Appearance',lever.bottom>tables.top+1&&'switch covers tables',tables.bottom>drawing.top+1&&tables.right>drawing.left+1&&'tables cover drawing',[why,drawing,readout].some(r=>!r.height||r.bottom>limit||r.left<0||r.right>innerWidth)&&'unreachable drawing or readout',stage.bottom>bottom+1&&'player covers stage', document.documentElement.scrollWidth !== innerWidth && 'page width'].filter(Boolean).join(', ');
        });
        if (issue) failures.push(`run ${i+1}, ${await page.locator('.p-count').innerText()}: ${issue}`);
        if(!await next.isEnabled())break;
        await next.click();
      }
      await page.getByRole('button',{name:'Play',exact:true}).click();
      if(i===0){
        const offset=await page.locator('.stage').evaluate(stage=>{stage.scrollTop=90;return stage.scrollTop;});
        await page.waitForFunction(()=>document.querySelectorAll('.phase')[1].getAttribute('aria-pressed')==='true');
        assert.ok(offset>0 && Math.abs(await page.locator('.stage').evaluate(stage=>stage.scrollTop)-offset)<1,'Playback moved the reader');
      }
      await page.locator('.why').click();
      if(!await page.getByRole('button',{name:'Play',exact:true}).count())failures.push('Why left playback running');
      if(!await page.evaluate(()=>document.activeElement.matches('.model-comparison')&&[...document.querySelectorAll('.cell')].every(e=>e.getBoundingClientRect().height>0)&&document.querySelector('.stage').scrollTop>0))failures.push('Why did not reveal both claims');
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
    console.log('All five runs keep the whole drawing in the stage and the player clear at both phone sizes.');
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
