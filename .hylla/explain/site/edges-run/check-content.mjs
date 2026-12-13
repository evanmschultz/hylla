// Run beside the player: node check-content.mjs
import { readFileSync } from 'node:fs';
const g = JSON.parse(readFileSync(new URL('./content.json', import.meta.url), 'utf8'));
function need(value, why) { if (!value) throw Error(why); }
const tours = ['a-changes', 'b-changes', 'deletion', 'branch-merge', 'code-today'];
need(JSON.stringify(g.tours.map(t => t.id)) === JSON.stringify(tours), 'Expected the five edge tours');
need(g.meta.ruling === "An edge is a connection to the EXACT nodes that call each other … there needs to be a NEW edge connecting to B from that new 'version' of A … edges don't hold versioning. they are just edges!", 'Missing public endpoint ruling');
for (const tour of g.tours) {
  const target=g.targets[tour.id], owner=g.nodes.find(n=>n.id===target?.node);
  need(target && tour.steps.includes(target.decisive),`Missing decisive step: ${tour.id}`);
  const quote=owner?.deep.filter(d=>d.type==='quote')[target.quote];
  need(quote?.by==='Developer' && quote.text.trim(),`Missing target quote: ${tour.id}/${target.node}/${target.quote}`);
  need(owner.refs.includes(target.source) && g.sources[target.source]?.title?.trim() && g.sources[target.source].card,`Missing named target source: ${tour.id}/${target.source}`);
  need(tour.steps.length >= 2, `Show the setup and changes: ${tour.id}`);
  need(tour.current?.text && (/^crates\/[^:]+:\d/.test(tour.current.ref) || tour.current.ref === 'Not proven'), `Source the comparison: ${tour.id}`);
  need(new Set(tour.steps).size >= 2, `Run needs two distinct events: ${tour.id}`);
  const changes = tour.steps.map(id => g.nodes.find(n => n.id === id)?.station);
  need(new Set(changes.map(s => JSON.stringify([g.states[s.before], g.states[s.after]]))).size === changes.length, `Repeated transition: ${tour.id}`);
  for (const id of tour.steps) {
    const n = g.nodes.find(n => n.id === id);
    need(n?.station && n.refs.length, `Missing station or evidence: ${id}`);
    need(JSON.stringify(g.states[n.station.before]) !== JSON.stringify(g.states[n.station.after]), `No change in ${id}`);
    for (const key of ['before', 'after']) {
      const s = g.states[n.station[key]];
      need(s?.nodes.length && Array.isArray(s.edges), `Missing rows: ${id}/${key}`);
      for (const e of s.edges) for (const end of [e.from, e.to]) {
        need(s.nodes.some(r => (e.window ? r.path : r.id) === end), `Unknown endpoint: ${end}`);
      }
    }
    const added = g.states[n.station.after].edges.filter(e => !g.states[n.station.before].edges.some(b => b.id === e.id));
    need(added.length <= 1 && added[0]?.id === n.station.newEdge, `Wrong new-edge cue: ${id}`);
    need(g.states[n.station.after].nodes.some(r => r.id === n.station.focus), `Missing focus: ${id}`);
  }
}
for (const item of [...g.nodes, ...g.tours]) need(item.one_line.length <= 90, `Long summary: ${item.id}`);
const byId = new Map(g.nodes.map(n => [n.id, n]));
const links = new Map(g.nodes.map(n => [n.id, []]));
for (const {from,to} of g.edges) {
  need(links.has(from) && links.has(to), `Unknown connection: ${from}/${to}`);
  links.get(from).push(to);
  links.get(to).push(from);
}
const seen = new Set();
function visit(id) { if (!seen.has(id)) { seen.add(id); links.get(id).forEach(visit); } }
visit(g.nodes.find(n => !n.parent).id);
need(seen.size === g.nodes.length, 'Unreachable detail');
for (const n of g.nodes) for (const ref of n.refs) need(g.sources[ref] || /^crates\/[^:]+:\d/.test(ref), `Indirect source: ${ref}`);
for (const id of ['corpus-b-edit','corpus-deleted']) need(byId.get(id).evidence === 'research', `Inference presented as ruling: ${id}`);
for (const id of ['corpus-merge','corpus-conflict']) need(byId.get(id).deep.some(d => d.type === 'quote' && d.by === 'Developer' && d.text === 'Your recs are right'), `Missing branch answer: ${id}`);
need(byId.get('corpus-kept').evidence === 'test' && byId.get('corpus-kept').deep.some(d => /read, not run/i.test(d.text)), 'Mark the retained caller as test source read, not run');
for (const [tourId, row] of [['a-changes','A2'], ['b-changes','B2']]) {
  const [edit, call] = g.tours.find(t => t.id === tourId).steps.slice(-2).map(id => byId.get(id).station);
  need(edit.after === call.before && edit.focus === row, `Follow the new row in ${tourId}`);
  const start = g.states[edit.before], middle = g.states[edit.after], end = g.states[call.after];
  need(!start.nodes.some(n => n.id === row) && middle.nodes.some(n => n.id === row), `Missing row change: ${tourId}`);
  need(JSON.stringify(start.edges) === JSON.stringify(middle.edges) && JSON.stringify(start.edges) === JSON.stringify(end.edges.slice(0,1)), `Keep E1: ${tourId}`);
  const edge = end.edges[1];
  need(end.edges.length === 2 && edge.id === 'E2' && edge.from === (row === 'A2' ? 'A2':'A1') && edge.to === (row === 'B2' ? 'B2':'B1'), `Wrong new call: ${tourId}`);
}
for (const [key, changed, same] of [['new-a','A','B'],['new-b','B','A']]) {
  const s=g.states[key];
  for (const [row,window] of Object.entries({[changed+'1']:[1,2],[changed+'2']:[2,null],[same+'1']:[1,null]})) need(JSON.stringify(s.nodeWindows?.[row])===JSON.stringify(window), `Show worked node windows: ${key}/${row}`);
  for (const at of [1,2]) {
    const live=id=>{const [lo,hi]=s.nodeWindows[id];return lo<=at && (hi===null||at<hi);};
    need(s.edges.filter(e=>live(e.from)&&live(e.to)).map(e=>e.id).join()===`E${at}`, `Read at ${at}: ${key}`);
  }
}
for (const tour of g.tours.slice(0,4)) for (const id of tour.steps) for (const k of ['before','after']) need(g.states[byId.get(id).station[k]].edges.every(e=>!('window' in e)),`Ruled edge has a window: ${id}`);
for (const key of ['adopt','resolved']) need(g.states[key].nodes.find(r=>r.id==='B1').state==='main + branch',`B1 remains visible in both views after ${key}`);
need(g.tours.find(t=>t.id==='branch-merge').steps[0]==='corpus-create-branch','Show branch creation before its edit');
const [removed, read] = g.tours.find(t => t.id === 'deletion').steps.map(id => byId.get(id).station);
need(removed.before==='pair' && removed.after===read.before && read.after==='old-read' && [removed.after,read.after].every(k=>JSON.stringify(g.states.pair.edges)===JSON.stringify(g.states[k].edges)), 'Deletion and the earlier read keep the original edge');
const root = byId.get('all-hylla');
need(root.deep.some(d => d.by === 'Developer, asking about edge lifetime' && d.text === 'The simple is edges don’t hold “versions” right? They just connect? That is simplest and solves this?'), 'Distinguish the lifetime question from the ruling');
for (const text of ['An edge is a connection to the EXACT nodes that call each other.', 'edges don’t hold versioning. they are just edges!']) need(root.deep.some(d => d.by === 'Developer' && d.text === text), `Missing ruling: ${text}`);
for (const s of Object.values(g.sources)) need(s.title && s.card && !s.href?.startsWith('hylla:'), 'Use titled offline board citations');
const [a,b] = ['path-new-a','path-new-b'].map(k => g.states[k].edges);
need(a.length === 2 && a[0].window[1] === 2 && a[1].window[1] === null, 'Changed caller replaces its call');
need(b.length === 1 && b[0].id === g.states['path-start'].edges[0].id && b[0].window[1] === null, 'Kept caller retains its call');
console.log('OK: five playable runs; distinct events, endpoints, focus, new edges and source evidence checked.');
