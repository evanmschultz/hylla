import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {Script,runInNewContext} from 'node:vm';
const read=n=>readFileSync(new URL(n,import.meta.url),'utf8');
const html=read('index.html');
assert.ok(html.includes('Preact'), 'public artifact must contain the credited machine runtime');
assert.doesNotMatch(html, /<script[^>]+src=|<link[^>]+rel="stylesheet"|switcher\.js/i);
assert.ok(html.includes(read('style.css').trim()), 'built page must contain current stylesheet');
for (const tone of ['writes','closes','feeds']) assert.match(html,new RegExp(`\\.row-${tone} > \\.row-body\\s*\\{animation:`),`missing ${tone} motion on changed row`);
assert.match(html,/\.pipe\.wire-written\s*\{stroke:var\(--writes\)/,'written wire needs a persistent stroke');
const scripts=[...html.matchAll(/<script([^>]*)>([\s\S]*?)<\/script>/g)];
assert.equal(scripts.length,2);
assert.ok(html.includes('grid-template-areas'), 'public artifact must lay out a connected machine');
const data=JSON.parse(scripts[0][2]);
assert.deepEqual(data,JSON.parse(read('content.json')));
new Script(scripts[1][2]);
const machine=runInNewContext(scripts[1][2]+'\n;diagramModel');
for(const tour of data.tours){assert.ok(tour.steps.length);for(const id of tour.steps){
 const step=data.nodes.find(n=>n.id===id);for(const phase of ['before','after']){
 const state=data.states[step.station[phase]], graph=machine(state);
 assert.equal(graph.wires.length,state.edges.length);
 for(const wire of graph.wires){for(const end of [wire.from,wire.to])assert.ok(graph.ports.some(p=>p.id===end.id));assert.ok(wire.d.startsWith(`M${wire.from.x},${wire.from.y}`));assert.ok(wire.d.endsWith(`${wire.to.x},${wire.to.y}`));}
 for(const row of state.nodes)assert.ok(graph.ports.some(p=>p.id===row.id));
 }}}
// Drive the built player's handlers on real VNodes. Capture render requests rather
// than pretending to measure DOM geometry or dispatch native browser events.
const app={querySelector:()=>null,querySelectorAll:()=>[]},portal={firstElementChild:{style:{},offsetWidth:50,offsetHeight:50},contains:()=>false};
const owner=()=>({isConnected:true,setAttribute(){},removeAttribute(){},contains:()=>false,getBoundingClientRect:()=>({left:0,top:0,bottom:10})});
let tree,peek,serial=0;const listeners={},timers=new Map();
const schedule=(fn,delay)=>{const id=++serial;timers.set(id,{fn,delay});return id;};
const cancel=id=>timers.delete(id);
function tick(){assert.equal(timers.size,1);const [id,job]=timers.entries().next().value;cancel(id);job.fn();}
const wide={matches:true,addEventListener(){}},reduce={matches:false,addEventListener(){}};
const doc={documentElement:{dataset:{}},getElementById:id=>id==='app'?app:portal,addEventListener:(type,fn)=>listeners[type]=fn};
const ctx={app,data,Element:class {},document:doc,innerWidth:900,innerHeight:800,window:{clearTimeout:cancel,setTimeout:schedule,addEventListener(){}},clearTimeout:cancel,matchMedia:q=>q.includes('width')?wide:q.includes('reduced')?reduce:{matches:true}};
// Evaluate without document to suppress auto-mount until render capture is ready.
const {createContext,runInContext}=await import('node:vm');
const vm=createContext({...ctx,document:undefined});
runInContext(scripts[1][2],vm);
Object.assign(vm,{document:doc,capture:(node,target)=>{if(target===app)tree=node;else peek=node;}});
runInContext('Preact.render=capture; mount(data)',vm);
const nodes=(v)=>!v||typeof v!=='object'?[]:Array.isArray(v)?v.flatMap(nodes):[v,...nodes(v.props.children)];
const cls=c=>nodes(tree).filter(v=>String(v.props.class??'').split(' ').includes(c));
const click=v=>v.props.onClick({detail:0,currentTarget:{}});
assert.equal(cls('endpoint-ruling')[0].props.children[0],data.meta.ruling);
const first=owner(),second=owner();
for(const [i,target] of [[0,first],[1,second]]){
 cls('run')[i].props.onPointerDown({pointerType:'touch'});listeners.pointerdown({target});
 cls('run')[i].props.onClick({detail:1,currentTarget:target});assert.ok(peek);assert.equal(cls('player').length,0);
}
listeners.keydown({key:'Escape'});
const run=cls('run')[0];run.props.onPointerEnter({pointerType:'mouse',currentTarget:first});tick();assert.ok(peek);
for(let tap=1;tap<=2;tap++){run.props.onPointerDown({pointerType:'touch'});run.props.onClick({detail:1,currentTarget:first});assert.equal(cls('player').length,tap-1);}
click(cls('back')[0]);
for(const [i,t] of data.tours.entries()){
 click(cls('run')[i]);assert.equal(cls('phase')[0].props['aria-pressed'],true);click(cls('primary')[0]);assert.equal(cls('phase')[0].props['aria-pressed'],true);tick();assert.equal(cls('phase')[1].props['aria-pressed'],true);
 click(cls('primary')[0]);assert.equal(timers.size,0);click(cls('primary')[0]);assert.equal(cls('phase')[1].props['aria-pressed'],true);
 tick();assert.equal(cls('pt')[1].props['aria-current'],'step');
 for(const [j,id] of t.steps.entries()){
  click(cls('pt')[j]);
  const text=v=>Array.isArray(v)?v.map(text).join(' '):v&&typeof v==='object'?text(v.props.children):String(v??'');
  assert.match(text(cls('legend')[0]),id==='corpus-read-deletion'?/Read example.*Only visibility changes/:/illustration frames.*not.*snapshots.*ingest order/i);
  assert.ok(text(cls('lead')[0]).trim());assert.doesNotMatch(text(cls('lead')[0]),/After:/);
  assert.equal(cls('phase')[0].props['aria-pressed'],true);click(cls('ghost')[1]);assert.equal(cls('phase')[1].props['aria-pressed'],true);assert.equal(cls('on').filter(v=>v.props['aria-current']==='step').length,1);
  const n=data.nodes.find(n=>n.id===id),s=n.station,before=data.states[s.before],after=data.states[s.after];
  assert.equal(cls('model-comparison').length,1);
  for(const [k,state] of [before,after].entries()){
   click(cls('phase')[k]);const tables=nodes(cls('tables')[0]).filter(v=>v.type==='table');
   const cells=(table,tag)=>nodes(table).filter(v=>v.type===tag).map(text).filter(Boolean);
   for(const blank of cls('blank')){assert.equal(blank.props['aria-hidden'],'true');assert.equal(text(blank),'');}
   const span=w=>w?`[${w[0]}, ${w[1]??'∞'})`:'—';
   assert.deepEqual(tables.map(v=>cells(v,'caption')[0]),['Nodes','Edges']);
   assert.deepEqual(cells(tables[0],'td'),state.nodes.flatMap(r=>[r.id,r.state,span(state.nodeWindows?.[r.id])]));
   assert.deepEqual(cells(tables[1],'td'),state.edges.length?state.edges.flatMap(e=>[e.id,e.from,e.to,...(t.id==='code-today'?[span(e.window)]:[])]):['No calls']);
   assert.doesNotMatch(text(cls('lead')[0]),/undefined/);assert.match(text(cls('cell')[0]),/Interpretation/);
   if(state.reads)assert.equal(text(cls('reads')[0]),state.reads);
   if(k && id==='corpus-kept')for(const surface of [cls('lead')[0],cls('cell')[1]])assert.match(text(surface),/test source · read, not run.*test expects/i);
  }
  assert.equal(cls('drawing').length,1);assert.equal(cls('lever').length,1);assert.equal(cls('reader').length,1);
  assert.deepEqual(cls('pdot').map(v=>v.props['data-wire']),after.edges.filter(e=>!before.edges.some(b=>b.id===e.id)).map(e=>e.id));
  const changes=after.nodes.flatMap(row=>{const old=before.nodes.find(r=>r.id===row.id);return old?.state===row.state||s.after==='old-read'?[]:[[row.id,!old?'writes':row.state==='history'?'closes':'feeds']];});
  const rowKeys=()=>Object.fromEntries(cls('graph-node').map(v=>[v.props['aria-label'].split(' · ')[0],v.key]));
  const checkEffects=()=>{
   for(const tone of ['writes','closes','feeds']){
    const expected=changes.filter(([,t])=>t===tone).map(([id])=>id);
    assert.deepEqual(cls('row-'+tone).map(v=>v.props['aria-label'].split(' · ')[0]),expected,`${id}: changed ${tone} rows`);
    assert.deepEqual(cls('tag').filter(v=>v.props.class.split(' ').includes('t-'+tone)&&!v.props['data-wire']).map(v=>v.props.children[0].split(' · ')[0]),expected);
   }
   assert.deepEqual(cls('wire-written').map(v=>[v.type,v.props['data-wire']]),s.newEdge?[['path',s.newEdge],['span',s.newEdge]]:[]);
   assert.deepEqual(cls('wire-closed').map(v=>[v.type,v.props['data-wire']]),id==='corpus-code'?[['path','P1'],['span','P1']]:[]);
   assert.equal(cls('row-body').length,cls('graph-node').length);
  };
  checkEffects();assert.equal(cls('done').length,j);
  const keys=cls('pdot').map(v=>v.key),rows=rowKeys();click(cls('theme')[0]);click(cls('phase')[1]);assert.deepEqual(cls('pdot').map(v=>v.key),keys);assert.deepEqual(rowKeys(),rows);
  cls('graph-node')[0].props.onPointerEnter({pointerType:'mouse',currentTarget:first});tick();assert.deepEqual(rowKeys(),rows);assert.deepEqual(cls('pdot').map(v=>v.key),keys);listeners.pointerdown({target:second});
  click(cls('phase')[0]);assert.equal(cls('pdot').length+cls('wire-written').length+['writes','closes','feeds'].reduce((n,t)=>n+cls('row-'+t).length,0),0);reduce.matches=true;click(cls('phase')[1]);assert.equal(cls('pdot').length,0);checkEffects();for(const [id,key] of Object.entries(rowKeys()))assert.equal(key!==rows[id],changes.some(([r])=>r===id));reduce.matches=false;
  click(cls('nlink')[0]);assert.equal(cls('side')[0].props['aria-label'],n.title);assert.equal(cls('scrim').length,0);assert.ok(!cls('stage-col')[0].props.inert);
  assert.equal(cls('expanded').length+cls('evidence').length,0);click(cls('depth')[1]);assert.equal(cls('expanded').length,1);
  click(cls('depth')[2]);assert.equal(cls('evidence').length,1);click(cls('chip')[0]);assert.notEqual(cls('side')[0].props['aria-label'],n.title);
  click(cls('back')[0]);assert.equal(cls('side')[0].props['aria-label'],n.title);assert.equal(cls('evidence').length,1);
  wide.matches=false;click(cls('theme')[0]);assert.ok(cls('stage-col')[0].props.inert);assert.equal(cls('back').length,1);assert.ok(nodes(cls('side')[0]).includes(cls('back')[0]));click(cls('scrim')[0]);wide.matches=true;assert.equal(cls('side').length,0);
 }
 click(cls('back')[0]);assert.equal(cls('run').length,data.tours.length);
}
const key=k=>listeners.keydown({key:k,preventDefault(){}});
const hoverNode=()=>{cls('graph-node')[0].props.onPointerEnter({pointerType:'mouse',currentTarget:first});tick();assert.ok(peek);};
click(cls('run')[0]);hoverNode();key('ArrowRight');assert.ok(!peek);assert.equal(cls('phase')[1].props['aria-pressed'],true);
key('ArrowRight');assert.equal(cls('pt')[1].props['aria-current'],'step');key('ArrowLeft');assert.equal(cls('pt')[0].props['aria-current'],'step');
key(' ');assert.equal(cls('phase')[1].props['aria-pressed'],true,'Playing from After must not rewind');assert.equal(cls('primary')[0].props.children[0],'Pause');key(' ');assert.equal(cls('primary')[0].props.children[0],'Play');hoverNode();key('Escape');assert.ok(!peek);assert.equal(cls('player').length,1);
click(cls('nlink')[0]);click(cls('depth')[2]);cls('chip')[0].props.onPointerEnter({pointerType:'mouse',currentTarget:first});tick();assert.ok(peek);key('Escape');assert.ok(!peek);assert.equal(cls('side').length,1);key('Escape');assert.equal(cls('side').length,0);assert.equal(cls('player').length,1);key('Escape');assert.equal(cls('player').length,0);
click(cls('link')[0]);click(cls('depth')[2]);
const groups=nodes(cls('evidence')[0]).filter(v=>v.type==='section');
const quotes=label=>nodes(groups.find(v=>v.props['aria-label']===label)).filter(v=>v.type==='blockquote').map(v=>v.props.children[0]);
const lifetime='The simple is edges don’t hold “versions” right? They just connect? That is simplest and solves this?';
assert.deepEqual(quotes('Question'),[lifetime]);assert.ok(quotes('Developer ruling').length);assert.ok(!quotes('Developer ruling').includes(lifetime));
console.log('Standalone artifact: every step, wire endpoint, detail link/back and return to run list checked without a browser.');
