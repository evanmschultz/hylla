const assert = require('node:assert/strict');
const {chromium} = require('../../../../app/node_modules/@playwright/test');
const local = require('node:fs').readFileSync(require('node:path').join(__dirname,'index.html'),'utf8');
(async () => {
  const url = new URL(process.argv[2]); assert.equal(url.hostname,'127.0.0.1');
  const browser = await chromium.launch({headless:true});
  const issues=[];
  try {
    for (const [width,height] of [[1440,900],[1280,800],[1024,768],[900,900],[820,1180],[1180,820],[390,844],[844,390]]) {
      const page=await browser.newPage({viewport:{width,height},reducedMotion:'reduce'});
      await page.goto(`${url.origin}/edges-run/`);
      const served=await page.locator('style,script').allTextContents();
      for (const match of local.matchAll(/<(style|script)\b[^>]*>([\s\S]*?)<\/\1>/g)) assert.ok(served.includes(match[2]));
      await page.locator('.run').nth(0).focus(); await page.keyboard.press('Enter');
      const issue=msg=>issues.push(`${width}×${height}: ${msg}`);
      if (!await page.evaluate(()=>document.activeElement.matches('h1') && getComputedStyle(document.activeElement).outlineStyle==='none')) issue('title focus or outline');
      const geometry=()=>page.evaluate(()=>[...['.machine','.drawing svg','.drawing svg text'].flatMap(s=>{const el=document.querySelector(s),r=el.getBoundingClientRect();return [r.x,r.y,r.width,r.height,getComputedStyle(el).fontSize]})]);
      const geometryBefore=await geometry();
      if (process.argv[3] && width===1440) await page.screenshot({path:process.argv[3]});
      if (width===1440 && !await page.evaluate(()=>[...document.querySelectorAll('.cell,.cell cite,.cell small')].every(e=>{const r=e.getBoundingClientRect();return r.top>=0 && r.bottom<=document.querySelector('.player').getBoundingClientRect().top}))) issue('claim or citation behind player');
      // Activate without scrolling the underlying viewport to the inspector link.
      await page.evaluate(()=>document.querySelector('.nlink').click());
      assert.equal(await page.locator('.side').count(),1);
      if (JSON.stringify(geometryBefore)!==JSON.stringify(await geometry())) issue('inspector moved or resized stage/drawing or changed its font');
      if(!await page.evaluate(()=>document.activeElement.matches('.side h2')&&getComputedStyle(document.activeElement).outlineStyle==='none'))issue('inspector heading focus or outline');
      if(width>=900) for(const msg of await page.evaluate(()=>{
        const panel=document.querySelector('.side').getBoundingClientRect();
        return ['.drawing svg','.cell:last-child','.reader','.controls button:last-child'].filter(s=>{const r=document.querySelector(s).getBoundingClientRect();return Math.min(innerWidth,r.right,panel.right)>Math.max(0,r.left,panel.left)&&Math.min(innerHeight,r.bottom,panel.bottom)>Math.max(0,r.top,panel.top)}).map(s=>`inspector covers ${s}`);
      })) issue(msg);
      await page.keyboard.press('Escape');
      if(width===1440){
        await page.keyboard.press('Escape');
        for(let run=0;run<5;run++){
          await page.locator('.run').nth(run).focus();await page.keyboard.press('Enter');
          const count=await page.locator('.pt').count();
          for(let j=0;j<count;j++){
            await page.locator('.pt').nth(j).click();let before;
            for(const phase of ['Before','After']){
              await page.getByRole('button',{name:phase,exact:true}).click();
              const result=await page.evaluate(()=>{
                const d=JSON.parse(document.querySelector('#data').textContent), cell=document.querySelector('.cell'),quote=cell.querySelector('q')?.textContent;
                const ruled=d.nodes.flatMap(n=>n.deep.filter(p=>p.type==='quote').map(p=>p.text));
                const positions=['.machine','.cell'].flatMap(s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.y,...(s==='.machine'?[r.height]:[])]});
                const bottom=document.querySelector('.stage').getBoundingClientRect().bottom;
                return {positions,authentic:ruled.includes(quote)&&cell.textContent.includes('Developer ruling')&&cell.textContent.includes('Interpretation'),visible:[...document.querySelectorAll('.cell p,.cell cite')].every(el=>el.getBoundingClientRect().bottom<=bottom+1)};
              });
              if(!result.authentic)issue(`run ${run+1}.${j+1} ${phase}: no sourced quote separate from interpretation`);
              if(!result.visible)issue(`run ${run+1}.${j+1} ${phase}: claim or source below fold`);
              if(before&&JSON.stringify(before)!==JSON.stringify(result.positions))issue(`run ${run+1}.${j+1}: toggle shifted frame ${before} → ${result.positions}`);
              before=result.positions;
            }
          }
          if(run<4)await page.keyboard.press('Escape');
        }
      }
      const obscured=await page.evaluate(()=>{
        const stage=document.querySelector('.stage'),player=document.querySelector('.player');
        stage.scrollTop=stage.scrollHeight;
        return stage.getBoundingClientRect().bottom>player.getBoundingClientRect().top+1 || [...document.querySelectorAll('.cell cite,.cell small')].some(e=>e.getBoundingClientRect().bottom>player.getBoundingClientRect().top+1) || document.documentElement.scrollWidth!==innerWidth;
      });
      if(obscured)issue('claim citations unreachable above player or sideways scroll');
      await page.close();
    }
    assert.equal(issues.length,0,issues.join('\n'));
    console.log('Title focus, claim clearance and inspector geometry checked.');
  } finally {await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
