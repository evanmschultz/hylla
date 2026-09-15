// Advisory chains + in-range candidate OSV + direct table + full inventory TSV.
import fs from 'node:fs';
import { createRequire } from 'node:module';
const APP = '/Users/evanschultz/Developer/hylla/hylla/main/app';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe';
const req = createRequire(APP + '/package.json');
const semver = req(APP + '/node_modules/.pnpm/semver@7.8.5/node_modules/semver');
const rows = JSON.parse(fs.readFileSync(OUT + '/rows.json', 'utf8'));
const osv = JSON.parse(fs.readFileSync(OUT + '/osv.json', 'utf8'));
const byKey = new Map(rows.map((r) => [r.key, r]));
function chains(key, depth = 0, seen = new Set()) {
  const r = byKey.get(key);
  if (!r) return [key + '(?)'];
  if (r.direct) return [key + '[direct ' + r.direct.kind + ' ' + r.direct.specifier + ']'];
  if (depth > 12 || seen.has(key)) return [key + '(cycle)'];
  seen.add(key);
  const out = [];
  for (const p of r.parents) for (const c of chains(p.parent, depth + 1, new Set(seen))) { out.push(c + ' -> ' + key + ' via ' + JSON.stringify(p.range)); if (out.length > 3) return out; }
  return out;
}
async function osvBatch(qs) {
  const r = await fetch('https://api.osv.dev/v1/querybatch', { method: 'POST', body: JSON.stringify({ queries: qs.map(([n, v]) => ({ package: { ecosystem: 'npm', name: n }, version: v })) }), signal: AbortSignal.timeout(60000) });
  return (await r.json()).results.map((x) => (x.vulns || []).map((v) => v.id));
}
const fixedOf = (id, name) => (osv.vulns[id].affected || []).filter((a) => a.name === name).flatMap((a) => (a.ranges || []).flatMap((rg) => rg.events.map((e) => Object.entries(e)[0].join('=')))).join(' ');
const hits = rows.filter((r) => r.osv_locked.length);
const inRangeQ = [];
for (const r of hits) for (const v of new Set(r.max_eligible_within_declared_ranges.filter(Boolean))) inRangeQ.push([r.name, v]);
const inRangeRes = await osvBatch(inRangeQ);
const inRangeMap = new Map(inRangeQ.map((q, i) => [q.join('@'), inRangeRes[i]]));
let md = '';
for (const r of hits) {
  md += `\n#### ${r.key}  (release ${r.release_utc}, age ${r.age_h}h)\n`;
  for (const id of r.osv_locked) { const v = osv.vulns[id]; md += `- ${id} ${v.aliases?.join(',') || ''} sev=${v.severity || '?'} published=${v.published} withdrawn=${v.withdrawn || 'no'} — "${v.summary}" — events(${r.name}): ${fixedOf(id, r.name)}\n`; }
  md += `- latest eligible stable: ${r.latest_eligible_stable} (${r.latest_eligible_release_utc}); OSV at that version: ${JSON.stringify(r.osv_latest_eligible)}\n`;
  md += `- parent ranges → max eligible inside each: ${r.parents.length ? r.parents.map((p, i) => p.parent + ' ' + JSON.stringify(p.range) + ' → ' + r.max_eligible_within_declared_ranges[i] + ' OSV ' + JSON.stringify(inRangeMap.get(r.name + '@' + r.max_eligible_within_declared_ranges[i]) || null)).join('; ') : 'direct ' + r.direct.specifier + ' → ' + r.max_eligible_within_declared_ranges[0] + ' OSV ' + JSON.stringify(inRangeMap.get(r.name + '@' + r.max_eligible_within_declared_ranges[0]))}\n`;
  md += `- chains to importer: ${chains(r.key).join(' | ')}\n`;
}
fs.writeFileSync(OUT + '/advisories.md', md);
// direct table
let dt = '| key (package.json) | kind | specifier | locked | release UTC | age h | latest eligible stable (release UTC) | max eligible in specifier | young (<=72h) newer | deprecated | OSV locked | OSV latest-eligible |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n';
for (const r of rows.filter((x) => x.direct).sort((a, b) => a.name.localeCompare(b.name))) {
  dt += `| ${r.name} | ${r.direct.kind} | ${r.direct.specifier} | ${r.version} | ${r.release_utc} | ${r.age_h} | ${r.latest_eligible_stable} (${r.latest_eligible_release_utc})${r.is_latest_eligible ? ' =LOCKED' : ''} | ${r.max_eligible_within_declared_ranges[0]} | ${r.newer_younger_than_72h.join(',') || '-'} | ${r.deprecated ? 'YES' : 'no'} | ${r.osv_locked.join(',') || 'none'} | ${r.osv_latest_eligible.join(',') || 'none'} |\n`;
}
fs.writeFileSync(OUT + '/directs.md', dt);
// full TSV
let tsv = 'key\trelease_utc\tage_h\tlock_sha512==registry\tdeprecated\tlatest_eligible_stable@release_utc\tis_latest_eligible\tmax_eligible_in_parent_ranges\tosv_locked\tosv_latest_eligible\tparents(parent range)\n';
for (const r of rows) {
  tsv += [r.key, r.release_utc, r.age_h, r.integrity_match ? 'match' : 'MISMATCH', r.deprecated ? 'DEPRECATED' : '-', r.latest_eligible_stable + '@' + r.latest_eligible_release_utc, r.is_latest_eligible ? 'Y' : 'N', [...new Set(r.max_eligible_within_declared_ranges)].join('|') || '-', r.osv_locked.join(',') || '-', r.osv_latest_eligible.join(',') || '-', r.direct ? 'IMPORTER ' + r.direct.kind + ' ' + r.direct.specifier : r.parents.slice(0, 4).map((p) => p.parent + ' ' + p.range).join('; ') + (r.parents.length > 4 ? ` (+${r.parents.length - 4})` : '')].join('\t') + '\n';
}
fs.writeFileSync(OUT + '/inventory.tsv', tsv);
const noParent = rows.filter((r) => !r.direct && !r.parents.length).map((r) => r.key);
const qmark = rows.filter((r) => r.parents.some((p) => p.range === '?')).map((r) => r.key + ' <- ' + r.parents.filter((p) => p.range === '?').map((p) => p.parent).join(','));
const behindInRange = rows.filter((r) => r.max_eligible_within_declared_ranges.some((v) => v && v !== r.version && semver.gt(v, r.version))).length;
console.log(JSON.stringify({ hits: hits.length, inRangeQ: inRangeQ.length, noParent, qmark, behindInRange, notLatest: rows.filter((r) => !r.is_latest_eligible).length, osvCandidateHits: rows.filter((r) => r.osv_latest_eligible.length).map((r) => r.name + '@' + r.latest_eligible_stable + ' ' + r.osv_latest_eligible) }, null, 1));
