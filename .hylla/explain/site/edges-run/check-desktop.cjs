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
      if(width===1440 && Math.abs(geometryBefore[0]+geometryBefore[2]/2-width/2)>1)issue('closed machine is not centered');
      const stability=await page.evaluate(()=>{
        const issues=[],click=s=>document.querySelector(s).click(),rect=s=>document.querySelector(s).getBoundingClientRect();
        click('.player .x');
        for(let run=0;run<5;run++){
          document.querySelectorAll('.run')[run].click();let scale;
          for(const pt of document.querySelectorAll('.pt')){
            let before;
            for(const phase of document.querySelectorAll('.phase')){
              if(!pt.matches('[aria-current=step]')||phase.getAttribute('aria-pressed')!=='true')click('.controls button:last-child');
              if(!pt.matches('[aria-current=step]')||phase.getAttribute('aria-pressed')!=='true')throw Error('Next missed expected frame');const svg=document.querySelector('.drawing svg'),current=svg.getScreenCTM().a;
              if(scale!==undefined&&Math.abs(scale-current)>.001)issues.push(`run ${run+1}: scale changed`);scale=current;
              if([...svg.querySelectorAll('text')].some(t=>parseFloat(getComputedStyle(t).fontSize)*t.getScreenCTM().a<11))issues.push(`run ${run+1}: caption below 11px`);
              const d=document.querySelector('.drawing'), dr=d.getBoundingClientRect(), sr=svg.getBoundingClientRect();
              const data=JSON.parse(document.querySelector('#data').textContent),station=data.nodes.find(n=>n.title===pt.getAttribute('aria-label')).station;
              const after=phase.textContent==='After', prior=data.states[station.before], state=data.states[after?station.after:station.before];
              const name=`${run+1}/${pt.getAttribute('aria-label')} ${phase.textContent}`, fail=m=>issues.push(`${name}: ${m}`);
              if(d.scrollHeight>d.clientHeight||d.scrollWidth>d.clientWidth)fail('drawing needs inner scroll');
              if(svg.querySelectorAll('.wire .pipe').length!==state.edges.length||svg.querySelectorAll('.wire rect').length!==state.edges.length)fail('missing wire or label background');
              const ids=[...state.nodes.map(n=>n.id),...(state.edges.some(e=>e.window)?['A','B']:[])];
              const eq=(actual,expected)=>JSON.stringify(actual.sort())===JSON.stringify(expected.sort());
              if(!eq([...svg.querySelectorAll('.graph-node')].map(g=>g.querySelector('text')?.textContent),ids))fail('missing row');
              if(svg.querySelectorAll('.row-body').length!==ids.length||svg.querySelectorAll('.node-state').length!==ids.length||svg.querySelectorAll('.node-title').length!==2||svg.querySelectorAll('.wire-label').length!==state.edges.length||svg.querySelectorAll('.lens').length!==Number(after&&ids.includes(station.focus)))fail('missing drawing part');
              const chips=after?[...state.nodes.filter(n=>station.after!=='old-read'&&!prior.nodes.some(o=>o.id===n.id&&o.state===n.state)).map(n=>`${n.id} · ${n.state}`),...state.edges.filter(e=>e.window?.[1]!=null&&prior.edges.some(o=>o.id===e.id&&o.window?.[1]===null)).map(e=>`${e.id} · closed at ${e.window[1]}`),...(station.newEdge?[`${station.newEdge} · new call`]:[])]:[];
              if(!eq([...d.querySelectorAll('.tag')].map(e=>e.textContent),chips))fail('missing change chip');
              const inside=(r,b)=>r.width>0&&r.height>0&&r.left>=b.left-.5&&r.right<=b.right+.5&&r.top>=b.top-.5&&r.bottom<=b.bottom+.5;
              const client={left:dr.left+d.clientLeft,top:dr.top+d.clientTop,right:dr.left+d.clientLeft+d.clientWidth,bottom:dr.top+d.clientTop+d.clientHeight};
              for(const el of d.querySelectorAll('ellipse,svg text,.wire rect,.tag,.legend')){
                const boxes=[el.getBoundingClientRect()];if(el.textContent){const range=document.createRange();range.selectNodeContents(el);boxes.push(...range.getClientRects());}
                if(!el.checkVisibility({opacityProperty:true,visibilityProperty:true})||boxes.some(r=>!inside(r,client)||(el.closest('svg')&&!inside(r,sr))))fail(`clipped ${el.textContent||el.getAttribute('class')}`);
              }
              const stage=document.querySelector('.stage'),player=rect('.player');
              const bounds=stage.getBoundingClientRect(),visible={left:bounds.left,right:bounds.right,top:bounds.top,bottom:Math.min(bounds.bottom,player.top)};
              const onScreen=el=>{const range=document.createRange();range.selectNodeContents(el);return inside(el.getBoundingClientRect(),visible)&&[...range.getClientRects()].every(r=>inside(r,visible))};
              const landscape=innerWidth===844&&innerHeight===390;
              if(!landscape){
                for(const el of d.querySelectorAll('ellipse,svg text,.wire rect,.tag,.legend'))if(!onScreen(el))fail(`off screen: ${el.textContent||el.getAttribute('class')}`);
                for(const el of document.querySelectorAll('.wire .pipe')){const r=el.getBoundingClientRect();if(r.left<visible.left||r.right>visible.right||r.top<visible.top||r.bottom>visible.bottom)fail('off screen wire')}
                for(const el of document.querySelectorAll(innerWidth<=1150?'.reader strong,.reader button':'.reader strong,.reader .nlink'))if(!onScreen(el))fail(`off screen: ${el.textContent}`);
              }
              if(innerWidth===390&&rect('.tables table:nth-child(2)').top<=rect('.tables table:first-child').bottom)fail('tables not vertically separated');
              if(innerWidth===1440&&[...document.querySelectorAll('.cell')].some(el=>!onScreen(el)))fail('claim or citation outside visible stage');
              // After checking entry without scrolling, prove each line is reachable by scrolling the stage alone.
              const saved=stage.scrollTop;
              const readable=landscape?'.cell p,.cell cite,.drawing svg text,.drawing ellipse,.drawing .wire rect,.drawing .tag':'.cell p,.cell cite';
              for(const el of document.querySelectorAll(readable)){
                const r=el.getBoundingClientRect();stage.scrollTop+=(r.top+r.bottom-visible.top-visible.bottom)/2;
                if(!onScreen(el))fail(`unreachable by stage scroll: ${el.textContent||el.tagName}`);
                stage.scrollTop=saved;
              }
              for(const cell of document.querySelectorAll('.tables td:nth-child(2)'))if(cell.textContent==='main + branch'){
                const textBounds=e=>{const range=document.createRange();range.selectNodeContents(e);return range.getBoundingClientRect()};
                if(textBounds(cell.nextElementSibling).left-textBounds(cell).right<4)fail('state touches Window');
              }
              const summary=document.querySelector('.tables .reads')?.getBoundingClientRect();
              if(summary){for(const other of ['.reader','.legend']){const r=rect(other);if(Math.min(summary.right,r.right)>Math.max(summary.left,r.left)&&Math.min(summary.bottom,r.bottom)>Math.max(summary.top,r.top))issues.push(`run ${run+1}: table summary overlaps ${other}`);}if(summary.bottom>rect('.machine').bottom+1)issues.push(`run ${run+1}: summary outside machine`);}
              const pos=['.tables table:first-child','.tables table:nth-child(2)','.model-comparison'].flatMap(s=>[rect(s).y,...(s.includes('table')?[rect(s).height]:[])]);
              if(before&&pos.some((v,i)=>Math.abs(before[i]-v)>1))fail(`toggle moved table or claim: ${before} → ${pos}`);before=pos;
            }
          }
          click('.player .x');
        }
        click('.run');return [...new Set(issues)];
      });stability.forEach(issue);
      if (process.argv[3] && width===1440) await page.screenshot({path:process.argv[3]});
      if (width===1440 && !await page.evaluate(()=>[...document.querySelectorAll('.cell,.cell cite,.cell small')].every(e=>{const r=e.getBoundingClientRect();return r.top>=0 && r.bottom<=document.querySelector('.player').getBoundingClientRect().top}))) issue('claim or citation behind player');
      // Activate without scrolling the underlying viewport to the inspector link.
      await page.evaluate(()=>document.querySelector('.nlink').click());
      assert.equal(await page.locator('.side').count(),1);
      if (JSON.stringify(geometryBefore)!==JSON.stringify(await geometry())) issue('inspector moved or resized stage/drawing or changed its font');
      if(!await page.evaluate(()=>document.activeElement.matches('.side h2')&&getComputedStyle(document.activeElement).outlineStyle==='none'))issue('inspector heading focus or outline');
      if(width>=900) for(const msg of await page.evaluate(()=>{
        const panel=document.querySelector('.side').getBoundingClientRect();
        return ['.drawing','.cell:last-child','.reader','.controls button:last-child'].filter(s=>{const r=document.querySelector(s).getBoundingClientRect();return Math.min(innerWidth,r.right,panel.right)>Math.max(0,r.left,panel.left)&&Math.min(innerHeight,r.bottom,panel.bottom)>Math.max(0,r.top,panel.top)}).map(s=>`inspector covers ${s}`);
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
                const tour=d.tours.find(t=>t.title===document.querySelector('.p-title').textContent),spec=d.targets[tour.id], decisive=tour.steps[Number(document.querySelector('.p-count').textContent.split('/')[0])-1]===spec.decisive;
                const exact=d.nodes.find(n=>n.id===spec.node).deep.filter(p=>p.type==='quote')[spec.quote].text;
                const positions=['.machine','.cell'].flatMap(s=>{const r=document.querySelector(s).getBoundingClientRect();return [r.y,...(s==='.machine'?[r.height]:[])]});
                const bottom=document.querySelector('.stage').getBoundingClientRect().bottom;
                return {positions,authentic:(decisive?quote===exact&&cell.textContent.includes('Developer ruling'):!quote&&cell.textContent.includes('Rule · see '+d.nodes.find(n=>n.id===spec.decisive).title))&&cell.querySelector('cite').textContent===d.sources[spec.source].title&&cell.textContent.includes('Interpretation'),visible:[...document.querySelectorAll('.cell p,.cell cite')].every(el=>el.getBoundingClientRect().bottom<=bottom+1)};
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
      console.log(`${width}×${height}: ${issues.some(msg=>msg.startsWith(`${width}×${height}:`))?'FAIL':'PASS'} · five runs, every Before/After`);
      await page.close();
    }
    assert.equal(issues.length,0,issues.join('\n'));
    console.log('Title focus, claim clearance and inspector geometry checked.');
  } finally {await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
