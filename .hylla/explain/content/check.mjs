// Node check for content.json. Run: node check.mjs [path]
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
const path = process.argv[2] || join(dirname(fileURLToPath(import.meta.url)), 'content.json');
const problems = [];
let g;
try { g = JSON.parse(readFileSync(path, 'utf8')); } catch (e) { console.log('FAIL: JSON does not parse: ' + e.message); process.exit(1); }
const nodes = g.nodes || [], edges = g.edges || [], tours = g.tours || [];
const byId = new Map();
for (const n of nodes) { if (byId.has(n.id)) problems.push('duplicate id ' + n.id); byId.set(n.id, n); }
const roots = nodes.filter(n => n.parent == null);
if (roots.length !== 1) problems.push('roots: ' + roots.length + ' (' + roots.map(r => r.id).join(', ') + ')');
for (const n of nodes) if (n.parent != null && !byId.has(n.parent)) problems.push('missing parent ' + n.parent + ' of ' + n.id);
for (const e of edges) for (const end of [e.from, e.to]) if (!byId.has(end)) problems.push('edge end missing ' + end + ' (' + e.from + ' -' + e.kind + '-> ' + e.to + ')');
for (const t of tours) for (const s of t.steps) if (!byId.has(s)) problems.push('tour ' + t.id + ' step missing ' + s);
const kids = new Map();
for (const n of nodes) if (n.parent != null) { if (!kids.has(n.parent)) kids.set(n.parent, []); kids.get(n.parent).push(n.id); }
const reached = new Set();
const stack = roots.map(r => r.id);
while (stack.length) { const id = stack.pop(); if (reached.has(id)) continue; reached.add(id); for (const k of kids.get(id) || []) stack.push(k); }
for (const n of nodes) if (!reached.has(n.id)) problems.push('not reachable from root: ' + n.id);
const words = s => (s || '').trim().split(/\s+/).filter(Boolean).length;
for (const n of nodes) {
  if ((n.one_line || '').length > 90) problems.push('one_line > 90 chars (' + n.one_line.length + '): ' + n.id);
  if (words(n.short) > 45) problems.push('short > 45 words (' + words(n.short) + '): ' + n.id);
  if (words(n.title) > 6) problems.push('title > 6 words (' + words(n.title) + '): ' + n.id);
  if (!kids.has(n.id) && !(n.short || '').trim() && !(n.deep || []).length) problems.push('leaf with no short and empty deep: ' + n.id);
}
console.log('nodes ' + nodes.length + ', edges ' + edges.length + ', tours ' + tours.length + ', roots ' + roots.map(r => r.id).join(', ') + ', reachable ' + reached.size);
if (problems.length) { console.log('FAIL: ' + problems.length + ' problem(s)'); for (const p of problems) console.log('  ' + p); process.exit(1); }
console.log('OK: all checks pass');
