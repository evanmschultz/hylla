// First-level prospective reachability for each direct candidate (latest eligible + max-in-specifier).
import fs from 'node:fs';
import { createRequire } from 'node:module';
const APP = '/Users/evanschultz/Developer/hylla/hylla/main/app';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe';
const req = createRequire(APP + '/package.json');
const semver = req(APP + '/node_modules/.pnpm/semver@7.8.5/node_modules/semver');
const NOW = Date.parse('2026-09-14T21:00:00Z'); const H72 = 72 * 3600e3;
const rows = JSON.parse(fs.readFileSync(OUT + '/rows.json', 'utf8'));
const lockVers = new Map(); for (const r of rows) { if (!lockVers.has(r.name)) lockVers.set(r.name, []); lockVers.get(r.name).push(r.version); }
async function P(n) {
  const f = OUT + '/npm/' + encodeURIComponent(n) + '.json';
  if (!fs.existsSync(f)) {
    const url = 'https://registry.npmjs.org/' + n.replace('/', '%2F');
    const r = await fetch(url, { signal: AbortSignal.timeout(60000) }); if (!r.ok) return null;
    const j = await r.json();
    fs.writeFileSync(f, JSON.stringify({ name: j.name, 'dist-tags': j['dist-tags'], time: j.time, fetched_utc: new Date().toISOString(), url, versions: Object.fromEntries(Object.entries(j.versions || {}).map(([v, m]) => [v, { deprecated: m.deprecated, dist: { integrity: m.dist?.integrity }, dependencies: m.dependencies, optionalDependencies: m.optionalDependencies, peerDependencies: m.peerDependencies, license: m.license }])) }));
  }
  return JSON.parse(fs.readFileSync(f, 'utf8'));
}
const lines = []; const newQ = [];
for (const r of rows.filter((x) => x.direct && !x.is_latest_eligible).sort((a, b) => a.name.localeCompare(b.name))) {
  const p = await P(r.name);
  for (const [label, cand] of [['latest-eligible', r.latest_eligible_stable], ['max-in-specifier', r.max_eligible_within_declared_ranges[0]]]) {
    if (!cand || cand === r.version) continue;
    if (label === 'max-in-specifier' && cand === r.latest_eligible_stable) continue;
    const m = p.versions[cand];
    const deps = { ...(m.dependencies || {}), ...(m.optionalDependencies || {}) };
    const out = [];
    for (const [dn, range] of Object.entries(deps)) {
      let target = dn, rg = range;
      if (String(range).startsWith('npm:')) { const s = range.slice(4); const i = s.lastIndexOf('@'); target = s.slice(0, i); rg = s.slice(i + 1); }
      const lv = lockVers.get(target) || [];
      let sat = null; try { sat = lv.filter((v) => semver.satisfies(v, rg)); } catch { sat = 'UNPARSEABLE'; }
      if (lv.length && sat !== 'UNPARSEABLE' && sat.length) continue; // an existing locked version satisfies
      const dp = await P(target);
      let best = null;
      if (dp) { const el = Object.keys(dp.versions).filter((v) => semver.valid(v) && !semver.prerelease(v) && !dp.versions[v].deprecated && dp.time[v] && NOW - Date.parse(dp.time[v]) > H72); try { best = semver.maxSatisfying(el, rg); } catch { best = 'UNPARSEABLE'; } }
      out.push(`${target}${target !== dn ? ' (alias ' + dn + ')' : ''} ${JSON.stringify(range)} locked=[${lv.join(',') || 'NEW'}] → max eligible ${best}${best && dp ? ' (' + dp.time[best] + ')' : ''}`);
      if (best && best !== 'UNPARSEABLE') newQ.push([target, best]);
    }
    const peers = Object.entries(m.peerDependencies || {}).map(([pn, pr]) => { const lv = lockVers.get(pn) || []; let ok; try { ok = lv.some((v) => semver.satisfies(v, pr)); } catch { ok = '?'; } return `${pn} ${JSON.stringify(pr)} ${ok ? 'ok' : 'UNSATISFIED-by-lock[' + lv.join(',') + ']'}`; });
    lines.push(`- **${r.name} ${r.version} → ${cand}** (${label}, ${p.time[cand]}): deps needing new resolution: ${out.length ? out.join('; ') : 'none (every dependency range satisfied by an already-locked version)'}; peers: ${peers.join('; ') || 'none'}`);
  }
}
const res = [];
for (let i = 0; i < newQ.length; i += 500) {
  const r = await fetch('https://api.osv.dev/v1/querybatch', { method: 'POST', body: JSON.stringify({ queries: newQ.slice(i, i + 500).map(([n, v]) => ({ package: { ecosystem: 'npm', name: n }, version: v })) }) });
  res.push(...(await r.json()).results);
}
const hits = newQ.map((q, i) => [q.join('@'), (res[i].vulns || []).map((v) => v.id)]).filter((x) => x[1].length);
fs.writeFileSync(OUT + '/prospect.md', lines.join('\n') + '\n\nOSV over ' + newQ.length + ' newly-resolved first-level candidates: ' + (hits.length ? JSON.stringify(hits) : 'zero hits') + '\n');
console.log('lines', lines.length, 'newQ', newQ.length, 'hits', JSON.stringify(hits));
