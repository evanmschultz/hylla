type Row = {id:string; path:string; state:string};
type Edge = {id:string; from:string; to:string; window?:[number,number|null]};
type Snapshot = {nodes:Row[]; edges:Edge[]; nodeWindows?:Record<string,[number,number|null]>; reads?:string};
type Idea = {id:string; parent:string|null; title:string; one_line:string; short:string; evidence:string; refs:string[]; deep:{type:string;text:string;by?:string}[]; station?:{before:string;after:string;focus:string;newEdge?:string}};
type Tour = {id:string; title:string; one_line:string; current:{text:string;ref:string}; steps:string[]};
type Content = {targets:Record<string,{decisive:string;node:string;source:string;quote:number}>;nodes:Idea[]; tours:Tour[]; states:Record<string,Snapshot>; edges:{from:string;to:string;label:string}[]; sources:Record<string,{title:string;card?:string;comment?:string}>;meta:{legend:string;ruling:string}};
type Port = {id:string; x:number; y:number; state:string; path:string};
function rowEffect(row:Row,prior:Snapshot){
 const old=prior.nodes.find(r=>r.id===row.id);
 if(!old)return {tone:'writes',label:`New ${row.path} row · ${row.id}`};
 if(old.state===row.state)return;
 if(row.state==='history')return {tone:'closes',label:`${row.id} leaves the live view`};
 if(old.state==='live'&&row.state.includes('main'))return {tone:'feeds',label:`${row.id} · ${row.state}`};
 if(old.state==='branch'&&row.state.includes('main'))return {tone:'feeds',label:`Main adopts ${row.id}`};
 if(old.state==='main + branch' && row.state==='main')return {tone:'feeds',label:`${row.id} stays on main`};
}
function diagramModel(state:Snapshot){
 const ports:Port[]=[];
 const paths=state.edges.some(e=>e.window);
 for(const side of ['A','B']){
  const rows=state.nodes.filter(r=>r.path===side),x=side==='A'?96:324;
  if(paths)ports.push({id:side,path:side,state:'path',x,y:48});
  rows.forEach((row,i)=>ports.push({...row,x,y:(paths?124:54)+i*80}));
 }
 const wires=state.edges.map((e,i)=>{
  const from=ports.find(p=>p.id===e.from)!,to=ports.find(p=>p.id===e.to)!;
  const lift=paths&&state.edges.length>1?(i?24:-24):0;
  const d=`M${from.x},${from.y} C176,${from.y+lift} 244,${to.y+lift} ${to.x},${to.y}`;
  return {...e,from,to,d,labelY:(from.y+to.y)/2+.75*lift,history:e.window?e.window[1]!==null:[from,to].some(p=>p.state==='history')};
 });
 return {ports,wires,height:Math.max(...ports.map(p=>p.y+(p.state==='main + branch'?75:54)))};
}

declare const Preact:{jsx:(tag:string,props:object,key?:string)=>object; render:(node:object|null,element:Element)=>void};
const h=(tag:string,props:Record<string,unknown>|null,...children:unknown[])=>Preact.jsx(tag,{...props,children},props?.key as string|undefined);
const evidence:Record<string,string>={'his-words':'Developer ruling',research:'Inference',code:'Code · read, not run',test:'Test source · read, not run','not-proven':'Not proven'};
function mount(data:Content){
 const root=data.nodes.find(n=>!n.parent)!,idea=(id:string)=>data.nodes.find(n=>n.id===id)!;
 const bounds=new Map(data.tours.map(t=>{
  const states=t.steps.flatMap(id=>{const s=idea(id).station!;return [data.states[s.before],data.states[s.after]];});
  const chips=Math.max(...t.steps.map(id=>{const s=idea(id).station!,prior=data.states[s.before],next=data.states[s.after];return next.nodes.filter(r=>rowEffect(r,prior)).length+next.edges.filter(e=>e.window?.[1]!=null&&prior.edges.some(o=>o.id===e.id&&o.window?.[1]===null)).length+Number(!!s.newEdge);}));
  return [t,{chipRows:Math.ceil(chips/2),height:Math.max(...states.map(s=>diagramModel(s).height)),nodes:Math.max(...states.map(s=>s.nodes.length)),edges:Math.max(...states.map(s=>s.edges.length))}];
 }));
 const mainComparison=data.tours.find(t=>t.id==='code-today')!.current;
 const app=document.getElementById('app')!,portal=document.getElementById('peek-root')!;
 let tour:Tour|null=null,step=0,side:Idea|null=null,depth=0,sideTrail:{node:Idea;depth:number}[]=[];
 let touch=false,tapped:Element|null=null,event=0,animated=false;
 const wide=matchMedia('(min-width:900px)');
 let clock:number|undefined,hover:number|undefined,exit:number|undefined,theme=0;
 let opener:Element|null=null;
 type Peek={owner:Element;title:string;text:string;go:()=>void;phase?:string;id?:string};
 let peek:Peek|null=null;
 const media=matchMedia('(hover:hover) and (pointer:fine)'),reduce=matchMedia('(prefers-reduced-motion:reduce)');
 const current=()=>tour?idea(tour.steps[step]):root;
 const focus=(el:Element|null)=>{if(el?.isConnected && 'focus' in el)(el as HTMLElement).focus({preventScroll:true});};
 const button=(s:string,fn:()=>void,cls='',props:Record<string,unknown>={})=>h('button',{type:'button',class:cls,onClick:fn,...props},s);
 function stop(){window.clearTimeout(clock);clock=undefined;}
 function hide(){tapped=null;clearTimeout(hover);clearTimeout(exit);if(peek){peek.owner.removeAttribute('aria-describedby');peek=null;Preact.render(null,portal);draw();}}
 function preview(p:Peek){if(!p.owner.isConnected)return;hide();peek=p;p.owner.setAttribute('aria-describedby','peek');draw();
  const r=p.owner.getBoundingClientRect();Preact.render(h('div',{id:'peek',class:'peek touch',role:'group','aria-label':p.title,style:{position:'fixed',pointerEvents:'auto',zIndex:85},onPointerEnter:()=>clearTimeout(exit),onPointerLeave:()=>leave()},h('div',{class:'pk-head'},h('b',null,p.title)),h('p',null,p.text),button('Go in',()=>{hide();p.go();},'btn pk-go')),portal);
  const el=portal.firstElementChild as HTMLElement;el.style.left=Math.max(8,Math.min(innerWidth-el.offsetWidth-8,r.left))+'px';el.style.top=(r.bottom+el.offsetHeight+12<=innerHeight?r.bottom+4:Math.max(8,r.top-el.offsetHeight-4))+'px';
 }
 function leave(){clearTimeout(hover);clearTimeout(exit);if(peek)exit=window.setTimeout(hide,220);}
 function interact(title:string,text:string,go:(el:Element)=>void,phase?:string,id?:string){
  function descriptor(el:Element):Peek{return {owner:el,title,text,phase,id,go:()=>go(el)};}
  return {'aria-label':title,onFocus:(e:FocusEvent)=>{const el=e.currentTarget as Element;if(media.matches&&el.matches(':focus-visible')&&el.closest('svg')){clearTimeout(hover);hover=window.setTimeout(()=>preview(descriptor(el)),100);}},onBlur:leave,onPointerDown:(e:PointerEvent)=>{touch=e.pointerType==='touch'||e.pointerType==='pen';clearTimeout(exit);clearTimeout(hover);},onPointerEnter:(e:PointerEvent)=>{if(!media.matches||e.pointerType==='touch'||e.pointerType==='pen')return;const p=descriptor(e.currentTarget as Element);clearTimeout(hover);clearTimeout(exit);hover=window.setTimeout(()=>preview(p),100);},onPointerLeave:(e:PointerEvent)=>{if(e.pointerType==='mouse')leave();},onClick:(e:MouseEvent)=>{const el=e.currentTarget as Element;if(e.detail!==0&&(touch||!media.matches)&&tapped!==el){preview(descriptor(el));tapped=el;return;}hide();go(el);}};
 }
 function inspect(n:Idea,el:Element){stop();hide();if(side)sideTrail.push({node:side,depth});else opener=el;side=n;depth=0;draw();focus(app.querySelector('.side h2'));}
 function closeSide(){hide();side=null;depth=0;sideTrail=[];draw();focus(opener);}
 function endRun(){const index=tour?data.tours.indexOf(tour):0;stop();hide();side=null;sideTrail=[];tour=null;step=0;draw();focus(app.querySelectorAll('.run')[index]);}
 function back(){hide();if(side&&depth){depth--;draw();focus(app.querySelector('.depthbar button[aria-pressed=true]'));return;}if(side&&sideTrail.length){const prev=sideTrail.pop()!;side=prev.node;depth=prev.depth;draw();focus(app.querySelector('.side h2'));}else if(side)closeSide();else if(tour)endRun();}
 let phase:'Before'|'After'='After';
 function select(i:number,p:typeof phase){hide();side=null;sideTrail=[];if(step!==i||phase!==p){event++;animated=p==='After'&&!reduce.matches;}step=i;phase=p;draw();}
 function start(t:Tour){stop();tour=t;step=-1;select(0,'Before');const stage=app.querySelector('.stage');if(stage)stage.scrollTop=0;if(document.scrollingElement)document.scrollingElement.scrollTop=0;focus(app.querySelector('h1'));}
 function setStep(i:number){stop();select(i,'Before');}
 function move(forward:boolean){
  if(!tour)return;
  if(forward && phase==='After' && step===tour.steps.length-1 || !forward && phase==='Before' && step===0)return;
  stop();
  if(forward)select(phase==='Before'?step:step+1,phase==='Before'?'After':'Before');
  else select(phase==='After'?step:step-1,phase==='After'?'Before':'After');
 }
 function play(){if(!tour)return;if(clock!==undefined){stop();draw();return;}
  const last=tour.steps.length-1;
  function tick(){clock=undefined;if(phase==='Before'){if(step<last)clock=window.setTimeout(tick,2800);select(step,'After');}
   else {clock=window.setTimeout(tick,1000);select(step+1,'Before');}}
  if(step===last&&phase==='After')select(0,'Before');
  clock=window.setTimeout(tick,phase==='Before'?1000:2800);draw();
 }
 function snapshot(key:string,phase:string,n:Idea,prior?:Snapshot){
  const state=data.states[key],graph=diagramModel(state),hot=peek?.phase===phase?peek.id:undefined;
  const lit=(w:typeof graph.wires[number])=>[w.id,w.from.id,w.to.id].includes(hot??'');
  const focusId=prior?n.station?.focus:undefined,written=prior?n.station?.newEdge:undefined;
  const closed=state.edges.filter(e=>e.window?.[1]!=null && prior?.edges.some(old=>old.id===e.id && old.window && old.window[1]===null));
  const changes=new Map(state.nodes.map(row=>[row.id,prior&&rowEffect(row,prior)]));
  function action(title:string,text:string,id:string){const attrs=interact(title,text,el=>inspect(n,el),phase,id);return {...attrs,tabindex:0,role:'button',onKeyDown:(e:KeyboardEvent)=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();inspect(n,e.currentTarget as Element);}}};}
  return h('section',{class:'drawing snapshot'},h('div',{class:'store-head station-head'},h('h3',null,phase),h('small',null,!state.edges.length?'No calls':state.edges.some(e=>e.window)?'Path endpoints':'Exact rows')),
   h('svg',{class:'wires',viewBox:`0 0 420 ${tour?bounds.get(tour)!.height:graph.height}`,width:'100%',role:'group','aria-label':`${phase}: stored node rows and calls`,style:{position:'relative',display:'block',height:'auto',pointerEvents:'auto'}},
   h('defs',null,...['live','past'].map(kind=>h('marker',{id:`arrow-${phase.replaceAll(' ','-')}-${kind}`,viewBox:'0 0 8 8',refX:8,refY:4,markerWidth:4,markerHeight:4,orient:'auto'},h('path',{d:'M0 0 L8 4 L0 8 Z',fill:kind==='past'?'var(--muted)':'var(--accent)'})))),
   ...['A','B'].map((p,i)=>h('text',{x:i?360:60,y:25,'text-anchor':'middle',fill:'currentColor',class:'node-title'},`${p} · ${i?'callee':'caller'}`)),
   ...graph.wires.map(w=>{
    const off=hot&&!lit(w);
    const span=w.window?` [${w.window[0]}, ${w.window[1]??'∞'})`:'';
    const title=`${w.id}: ${w.from.id} → ${w.to.id}${span}${w.history?' · history':''}`;
    return h('g',{key:w.id,...action(title,n.short,w.id),class:`wire ${w.history?'history':''}`,opacity:off?.24:1,style:{cursor:'pointer'}},
     h('path',{'data-wire':w.id,class:`pipe ${written===w.id?'wire-written':closed.some(e=>e.id===w.id)?'wire-closed':''} ${w.history?'history dash':''} ${hot?lit(w)?'lit':'dim':''}`,d:w.d,fill:'none',stroke:w.history?'var(--muted)':'var(--accent)','stroke-width':2,'marker-end':`url(#arrow-${phase.replaceAll(' ','-')}-${w.history?'past':'live'})`}),
     w.id===written&&animated&&h('circle',{key:`write-${event}`,class:'pdot t-writes','data-wire':w.id,r:4,style:{offsetPath:`path("${w.d}")`}}),
     h('path',{d:w.d,fill:'none',stroke:'transparent','stroke-width':18}),h('g',{transform:`translate(210 ${w.labelY+(w.id==='P2'?18:-10)})`},h('rect',{x:span?-61:-16,y:-17,width:span?122:32,height:22,rx:5,fill:'var(--card)'}),h('text',{class:'wire-label','text-anchor':'middle',fill:'currentColor'},w.id+span)));}),
   ...graph.ports.map(p=>{
    const path=p.state==='path',history=p.state==='history',selected=p.id===focusId;
    const related=!hot||hot===p.id||graph.wires.some(w=>lit(w)&&[w.from.id,w.to.id].includes(p.id));
    const tone=changes.get(p.id)?.tone;
    const viewed=key==='old-read'&&p.id==='A1';
    const x=p.path==='A'?p.x-34:p.x+34;
    return h('g',{key:tone?`${p.id}-${event}`:p.id,...action(`${p.id} · ${p.state}`,path?'This call names the path, not an individual stored row.':`Stored row ${p.id} for path ${p.path}. ${n.short}`,p.id),class:`node graph-node ${viewed?'hit-reads':''} ${hot&&related?'connected':''} ${history?'history':''} ${tone?'row-'+tone:''} ${selected&&tone?'hit-'+tone:''}`,opacity:related?1:.3,style:{cursor:'pointer'}},
     selected&&h('ellipse',{class:'lens',cx:x,cy:p.y,rx:39,ry:23,fill:'none',stroke:'var(--accent)',style:{opacity:1,fill:'none'}}),
     h('ellipse',{class:'row-body',cx:x,cy:p.y,rx:34,ry:18,fill:'var(--card)',stroke:history?'var(--muted)':'var(--accent)','stroke-width':2,'stroke-dasharray':history?'4 3':undefined}),
     h('text',{x,y:p.y+5,'text-anchor':'middle',fill:'currentColor'},p.id),h('text',{class:'node-state',x,y:p.y+32,'text-anchor':'middle','font-size':12,fill:'var(--muted)'},p.state==='main + branch'?[h('tspan',{x},'main +'),h('tspan',{x,dy:'1em'},'branch')]:p.state));})),
   tour&&h('div',{class:'tags',style:{'--chip-rows':bounds.get(tour)!.chipRows}},...state.nodes.map(r=>{const change=changes.get(r.id);return change&&h('span',{class:`tag t-${change.tone}`},`${r.id} · ${r.state}`);}),...closed.map(e=>h('span',{class:'tag t-closes wire-closed','data-wire':e.id},`${e.id} · closed at ${e.window![1]}`)),written&&h('span',{class:'tag t-writes wire-written','data-wire':written},`${written} · new call`)),n.station&&h('p',{class:'legend'},n.station.after==='old-read'?'Read example: switch from snapshot 2 to snapshot 1. Only visibility changes; storage does not.':'Illustration frames, not intermediate readable snapshots or ingest order.'));
 }
 function details(n:Idea){
  const isQuestion=(d:Idea['deep'][number])=>d.type==='question';
  const renderDetail=(d:Idea['deep'][number])=>d.type==='quote'||isQuestion(d)?h('blockquote',null,d.text,h('cite',null,d.by)):h('p',null,d.text);
  const label=evidence[n.evidence];
  return h('aside',{class:'side',role:wide.matches?'complementary':'dialog','aria-label':n.title,'aria-modal':wide.matches?undefined:true},h('div',{class:'insp'},!wide.matches&&button('‹ Back',back,'back'),button('×',closeSide,'x',{'aria-label':'Close details'}),h('small',{class:`ev ev-${n.evidence}`},n.station&&n.evidence==='his-words'?'Worked example of the ruling':n.deep.some(isQuestion)?'Developer ruling and question':label),h('h2',{tabIndex:-1},n.title),h('div',{class:'depthbar'},...['Why','Frame guide','Evidence & related'].map((label,i)=>button(label,()=>{depth=i;draw();},'depth',{'aria-pressed':depth===i}))),depth===0&&h('div',null,h('p',{class:'short'},n.short),h('cite',null,n.refs.map(r=>data.sources[r]?.title??r).join(' · '))),depth===1&&h('div',{class:'expanded'},h('p',null,data.meta.legend)),depth===2&&h('section',{class:'evidence'},n.deep.length>0&&h('section',{'aria-label':label},h('h3',null,label),...n.deep.filter(d=>!isQuestion(d)).map(renderDetail)),...n.deep.filter(isQuestion).map(d=>h('section',{'aria-label':'Question'},h('h3',null,'Question'),renderDetail(d))),h('h3',null,'Sources'),h('ul',null,...n.refs.map(ref=>{const src=data.sources[ref];return h('li',null,src?[src.title,src.card,src.comment].filter(Boolean).join(' · '):ref);})),h('h3',null,'Related'),...data.edges.filter(e=>e.from===n.id||e.to===n.id).map(e=>{const next=idea(e.from===n.id?e.to:e.from);return h('button',{class:'chip',...interact(next.title,outcome(next),el=>inspect(next,el))},`${e.label} · ${next.title}`);}))));}
 function controls(t:Tour){const last=t.steps.length-1;return h('section',{class:'player','aria-label':'Run controls'},h('div',{class:'p-top bar'},h('small',{class:'p-kind'},'Run'),h('strong',{class:'p-title'},t.title),h('span',{class:'p-count'},`${step+1} / ${last+1}`),button('×',endRun,'x',{'aria-label':'Close run'})),h('div',{class:'p-track track'},...t.steps.map((id,j)=>h('button',{class:`pt ${j===step?'on':j<step?'done':''}`,'aria-label':idea(id).title,'aria-current':j===step?'step':'false',onClick:()=>setStep(j)},h('span',null)))),h('div',{class:'p-ctl controls'},button('Previous',()=>move(false),'btn ghost',{disabled:step===0&&phase==='Before'}),button(clock?'Pause':'Play',play,'btn primary'),button('Next',()=>move(true),'btn ghost',{disabled:step===last&&phase==='After'})));}
 function effect(s:NonNullable<Idea['station']>){
  const before=data.states[s.before],after=data.states[s.after];
  const row=after.nodes.find(r=>r.id===s.focus)!;
  const newWire=after.edges.find(e=>e.id===s.newEdge);
  if(s.after==='old-read')return {tone:'reads',label:'Earlier read · E1 is visible'};
  if(newWire)return {tone:'writes',label:`New call ${newWire.id} · ${newWire.from} → ${newWire.to}`};
  return rowEffect(row,before)??{tone:'reads',label:`Same call ${after.edges[0].id} · ${after.edges[0].from} → ${after.edges[0].to}`};
 }
 function comparison(){return h('div',{class:'lever',role:'group','aria-label':'Compare before and after'},...(['Before','After'] as const).map(p=>button(p,()=>{stop();select(step,p);},'phase',{'aria-pressed':phase===p})));}
 function tables(state:Snapshot,prior?:Snapshot){
  const span=(w?:[number,number|null])=>w?`[${w[0]}, ${w[1]??'∞'})`:'—';
  const table=(caption:string,heads:string[],rows:{cells:string[];tone:string}[])=>{
   const size=bounds.get(tour!)![caption==='Nodes'?'nodes':'edges'];
   const body=rows.length?rows.map(r=>h('tr',{class:r.tone},...r.cells.map(c=>h('td',null,c)))):[h('tr',null,h('td',{colSpan:heads.length},'No calls'))];
   while(body.length<size)body.push(h('tr',{'aria-hidden':'true',class:'blank'},h('td',{colSpan:heads.length})));
   return h('table',null,h('caption',null,caption),h('thead',null,h('tr',null,...heads.map(c=>h('th',{scope:'col'},c)))),h('tbody',null,...body));
  };
  const paths=tour?.id==='code-today';
  return h('div',{class:'tables'},table('Nodes',['Row',current().station?.after==='old-read'?'Read view':'State','Window'],state.nodes.map(r=>({cells:[r.id,r.state,span(state.nodeWindows?.[r.id])],tone:r.state==='history'?'past':prior&&prior.nodes.some(p=>p.id===r.id&&p.state!==r.state)?'changed':prior&&!prior.nodes.some(p=>p.id===r.id)?'fresh':''}))),table('Edges',['Row','From','To',...(paths?['Window']:[])],state.edges.map(e=>({cells:[e.id,e.from,e.to,...(paths?[span(e.window)]:[])],tone:(e.window?e.window[1]!==null:state.nodes.some(r=>r.state==='history'&&[e.from,e.to].includes(r.id)))?'past':prior&&!prior.edges.some(p=>p.id===e.id)?'fresh':''}))),state.reads&&h('p',{class:'reads'},state.reads));
 }
 function target(n:Idea){
  const spec=data.targets[tour!.id],decisive=n.id===spec.decisive;
  const quote=idea(spec.node).deep.filter(d=>d.type==='quote')[spec.quote];
  const interpretation=tour?.id==='code-today'?'A path can keep its name even when its stored row changes. The target distinguishes those rows.':n.short;
  return h('div',{class:'cell'},h('h2',null,'Target · exact rows'),h('small',null,decisive?'Developer ruling':'Rule · see '+idea(spec.decisive).title),decisive&&h('q',null,quote.text),h('cite',null,data.sources[spec.source].title),h('p',null,h('b',null,'Interpretation · '),interpretation));
 }
 const starts:Record<string,string>={'caller-only':'Only the caller row A1 is present.','no-call':'A1 and B1 are live. No call joins them yet.',pair:'E1 joins A1 to B1. Both rows are live.','row-a':'A2 is live, but E1 still starts at A1.','row-b':'B2 is live, but E1 still ends at B1.',shared:'Main and branch both follow E1 from A1 to B1.',fork:'Main follows E1. The branch follows Ef.',conflict:'Reset: main changed A to Am; the branch changed A to Af.','path-start':'P1 joins paths A and B. Its window is open.',deleted:'The stored E1 still joins A1 to B1. Which read can see both?'};
 function outcome(n:Idea){return `${n.evidence==='test'?evidence.test+' · ':''}${n.one_line}`;}
 function draw(){const n=current(),s=n.station,result=s&&phase==='Before'?`${n.id==='corpus-kept'?'Reset: ':''}${starts[s.before]}`:outcome(n);
  Preact.render(h('div',{class:'app'},h('header',{class:'top',inert:side&&!wide.matches?true:undefined,style:{position:'sticky',top:0,zIndex:40}},(tour||side)&&!(side&&!wide.matches)&&button('‹ Back',back,'back'),h('div',{class:'brand',style:{display:'flex',gap:'8px',alignItems:'center'}},h('span',{class:'mark','aria-hidden':true},h('i',null),h('i',null),h('i',null)),h('strong',null,'Hylla'),h('em',{class:'sub'},'The edge machine')),h('div',{class:'tools'},button(['Auto','Light','Dark'][theme],()=>{theme=(theme+1)%3;const mode=['','light','dark'][theme];if(mode)document.documentElement.dataset.theme=mode;else delete document.documentElement.dataset.theme;draw();},'tool theme',{'aria-label':`Theme: ${['system','light','dark'][theme]}. Change theme.`}))),
   h('main',{class:'body'},h('div',{class:'stage-col',inert:side&&!wide.matches?true:undefined},h('section',{class:'stage'},h('article',{class:tour?'frame':'home',style:tour?undefined:{padding:'clamp(14px,3vw,32px)'}},h('small',{class:'eyebrow'},tour?`Edge machine / ${tour.title}`:'Corpus / Edge machine'),h('h1',{tabIndex:-1},n.title),h('p',{class:'lead'},result),
   s?h('div',{class:'machine'},comparison(),tables(data.states[phase==='After'?s.after:s.before],phase==='After'?data.states[s.before]:undefined),snapshot(phase==='After'?s.after:s.before,phase,n,phase==='After'?data.states[s.before]:undefined),h('section',{class:`reader station ${phase==='After'?'t-'+effect(s).tone:''}`},h('small',null,'Change readout'),h('strong',{class:'fx-v'},phase==='After'?effect(s).label:'Before the change'),button('Why?',()=>{stop();draw();const claims=app.querySelector('.model-comparison');claims?.scrollIntoView({block:'start'});focus(claims);},'why'),h('button',{class:'nlink',...interact(n.title,n.short,el=>inspect(n,el))},'Inspect this change'))):h('div',{class:'machine at-whole'},snapshot('pair','One call',n)),
   s&&tour&&h('section',{class:'pair model-comparison',tabIndex:-1,'aria-label':'Target and main code'},target(n),h('div',{class:'cell'},h('h2',null,'Main · code today'),h('p',null,tour.id==='code-today'?(n.evidence==='test'?evidence.test+' · '+n.short:mainComparison.text):tour.current.text),h('cite',{style:{overflowWrap:'anywhere'}},...(tour.id==='code-today'?[...new Set([...n.refs,mainComparison.ref])]:[tour.current.ref]).map(ref=>h('span',{style:{display:'block'}},ref))))),
   !s&&h('section',{class:'pair','aria-label':'Ruling and main code'},h('div',null,h('h2',null,'Target · developer ruling'),h('blockquote',{class:'endpoint-ruling'},data.meta.ruling,h('cite',null,`${data.sources.original.title} · ${data.sources.ruling.title}`))),h('div',null,h('h2',null,'Main · code today'),h('p',null,mainComparison.text),h('cite',{style:{overflowWrap:'anywhere'}},mainComparison.ref))),
   !s&&h('section',{class:'run-bank'},h('h2',null,'Choose a run'),h('div',{class:'runs'},...data.tours.map(t=>h('button',{class:'run',...interact(t.title,t.one_line,()=>start(t))},h('span',{class:'play','aria-hidden':true}),t.title))),h('button',{class:'link',...interact(root.title,root.short,el=>inspect(root,el))},'Read the ruling')))),tour&&controls(tour)),side&&!wide.matches&&h('div',{class:'sheet-scrim scrim',style:{position:'fixed',inset:0,zIndex:31,background:'rgb(10 16 24 / .28)'},onClick:closeSide}),side&&details(side))),app);
 }
 document.addEventListener('pointerdown',e=>{const target=e.target as Element;if(peek&&!portal.contains(target)&&!peek.owner.contains(target))hide();});
 document.addEventListener('keydown',e=>{
  const target=e.target instanceof Element?e.target:null;
  if(e.defaultPrevented||e.altKey||e.ctrlKey||e.metaKey||e.shiftKey||target?.closest('input,textarea,select,[contenteditable]'))return;
  if(e.key==='Escape'){if(peek)hide();else if(side)closeSide();else if(tour)endRun();else hide();return;}
  if(!tour||side||target?.closest('dialog,[role=dialog]'))return;
  if(e.key==='ArrowRight'){e.preventDefault();move(true);}
  else if(e.key==='ArrowLeft'){e.preventDefault();move(false);}
  else if(e.key===' '&&!target?.closest('button,a,[role=button]')){e.preventDefault();if(!e.repeat)play();}
 });
 window.addEventListener('resize',hide);window.addEventListener('scroll',hide,true);wide.addEventListener('change',draw);reduce.addEventListener('change',()=>{animated=false;draw();});draw();
}
if(typeof document!=='undefined')mount(JSON.parse(document.getElementById('data')!.textContent!));
