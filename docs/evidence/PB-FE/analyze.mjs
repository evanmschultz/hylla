// Reconcile lock packages vs cached packuments + OSV. Writes rows.json / rows.tsv / osv.json into OUT.
import fs from 'node:fs';
import { createRequire } from 'node:module';
const APP = '/Users/evanschultz/Developer/hylla/hylla/main/app';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe';
const req = createRequire(APP + '/package.json');
const semver = req(APP + '/node_modules/.pnpm/semver@7.8.5/node_modules/semver');
const YAML = req(APP + '/node_modules/.pnpm/yaml@2.9.0/node_modules/yaml');
const NOW = Date.parse(process.argv[2]);
const H72 = 72 * 3600 * 1000;
const lock = YAML.parse(fs.readFileSync(APP + '/pnpm-lock.yaml', 'utf8'));
const pkgjson = JSON.parse(fs.readFileSync(APP + '/package.json', 'utf8'));
const splitKey = (k) => { const b = k.indexOf('('); const kk = b < 0 ? k : k.slice(0, b); const i = kk.lastIndexOf('@'); return [kk.slice(0, i), kk.slice(i + 1)]; };
const pm = (n) => JSON.parse(fs.readFileSync(OUT + '/npm/' + encodeURIComponent(n) + '.json', 'utf8'));
const cache = new Map(); const P = (n) => { if (!cache.has(n)) cache.set(n, pm(n)); return cache.get(n); };

// parents from snapshots
const parents = new Map();
for (const [sk, sv] of Object.entries(lock.snapshots || {})) {
  const [pn, pv] = splitKey(sk);
  for (const kind of ['dependencies', 'optionalDependencies']) {
    for (const [cn, cvRaw] of Object.entries(sv?.[kind] || {})) {
      let cname = cn, cv = String(cvRaw).split('(')[0];
      if (cv.includes('@') && !/^\d/.test(cv)) { const [an, av] = splitKey(cv); cname = an; cv = av; } // npm alias
      const key = cname + '@' + cv;
      if (!parents.has(key)) parents.set(key, new Map());
      const man = P(pn).versions[pv] || {};
      const range = man.dependencies?.[cn] ?? man.optionalDependencies?.[cn] ?? man.peerDependencies?.[cn] ?? '?';
      parents.get(key).set(pn + '@' + pv, { alias: cname !== cn ? cn : undefined, range, kind });
    }
  }
}
const directs = new Map();
for (const kind of ['dependencies', 'devDependencies', 'optionalDependencies']) {
  for (const [n, d] of Object.entries(lock.importers['.'][kind] || {})) directs.set(n + '@' + String(d.version).split('(')[0], { kind, specifier: d.specifier, pkgjson: pkgjson[kind]?.[n] });
}
const rows = [];
for (const [k, v] of Object.entries(lock.packages)) {
  const [n, ver] = splitKey(k);
  const p = P(n);
  const m = p.versions[ver];
  const t = p.time?.[ver];
  const age = t ? (NOW - Date.parse(t)) / 3600000 : null;
  const stable = Object.keys(p.versions).filter((x) => semver.valid(x) && !semver.prerelease(x) && !p.versions[x].deprecated && p.time?.[x]);
  const eligible = stable.filter((x) => NOW - Date.parse(p.time[x]) > H72);
  const latestEligible = semver.maxSatisfying(eligible, '*');
  const young = stable.filter((x) => NOW - Date.parse(p.time[x]) <= H72 && semver.gt(x, latestEligible || '0.0.0'));
  const d = directs.get(k);
  const par = [...(parents.get(k) || new Map()).entries()].map(([pk, x]) => ({ parent: pk, range: x.range, alias: x.alias, kind: x.kind }));
  const ranges = d ? [d.specifier] : par.map((x) => x.range);
  const inRange = ranges.length ? ranges.map((r) => { try { return semver.maxSatisfying(eligible, r); } catch { return 'UNPARSEABLE'; } }) : [];
  rows.push({ key: k, name: n, version: ver, direct: d || null, parents: par,
    lock_integrity: v.resolution?.integrity || null, lock_resolution_other: v.resolution?.integrity ? null : v.resolution,
    registry_integrity: m?.dist?.integrity || null, integrity_match: !!(m && v.resolution?.integrity && m.dist.integrity === v.resolution.integrity),
    registry_signatures: m?.dist?.signatures ?? null, registry_attestations: !!m?.dist?.attestations,
    exists_in_registry: !!m, unpublished_listed: !m && !!t, deprecated: m?.deprecated || null,
    release_utc: t || null, age_h: age && +age.toFixed(1), eligible_by_age: age !== null && age > 72,
    latest_tag: p['dist-tags']?.latest, latest_eligible_stable: latestEligible, latest_eligible_release_utc: latestEligible ? p.time[latestEligible] : null,
    is_latest_eligible: latestEligible === ver, newer_younger_than_72h: young,
    max_eligible_within_declared_ranges: inRange, license: m?.license ?? p.license, fetched_utc: p.fetched_utc, url: p.url });
}
// OSV querybatch, locked versions + latest eligible
async function osvBatch(qs) {
  const res = [];
  for (let i = 0; i < qs.length; i += 500) {
    const r = await fetch('https://api.osv.dev/v1/querybatch', { method: 'POST', body: JSON.stringify({ queries: qs.slice(i, i + 500).map(([n, v]) => ({ package: { ecosystem: 'npm', name: n }, version: v })) }), signal: AbortSignal.timeout(60000) });
    if (!r.ok) throw new Error('osv ' + r.status);
    const j = await r.json();
    if (j.results.some((x) => x.next_page_token)) throw new Error('osv pagination not handled');
    res.push(...j.results);
  }
  return res;
}
const control = await osvBatch([['lodash', '4.17.20'], ['minimist', '1.2.5']]);
const lockedQ = rows.map((r) => [r.name, r.version]);
const lockedRes = await osvBatch(lockedQ);
const candQ = rows.filter((r) => r.latest_eligible_stable && !r.is_latest_eligible).map((r) => [r.name, r.latest_eligible_stable]);
const candRes = await osvBatch(candQ);
const vulnIds = new Set();
rows.forEach((r, i) => { r.osv_locked = (lockedRes[i].vulns || []).map((x) => x.id); r.osv_locked.forEach((x) => vulnIds.add(x)); });
const cm = new Map(candQ.map((q, i) => [q.join('@'), (candRes[i].vulns || []).map((x) => x.id)]));
rows.forEach((r) => { r.osv_latest_eligible = r.is_latest_eligible ? r.osv_locked : (cm.get(r.name + '@' + r.latest_eligible_stable) || []); r.osv_latest_eligible.forEach((x) => vulnIds.add(x)); });
const vulns = {};
for (const id of vulnIds) {
  const r = await fetch('https://api.osv.dev/v1/vulns/' + id, { signal: AbortSignal.timeout(60000) });
  const j = await r.json();
  vulns[id] = { id, aliases: j.aliases, summary: j.summary, published: j.published, modified: j.modified, withdrawn: j.withdrawn, severity: j.database_specific?.severity, affected: (j.affected || []).map((a) => ({ name: a.package?.name, ranges: a.ranges, versions: a.versions?.length })) };
}
fs.writeFileSync(OUT + '/rows.json', JSON.stringify(rows, null, 1));
fs.writeFileSync(OUT + '/osv.json', JSON.stringify({ queried_utc: new Date().toISOString(), control, locked_queries: lockedQ.length, candidate_queries: candQ.length, vulns }, null, 1));
const stats = { packages: rows.length, directs: directs.size, integrity_present: rows.filter((r) => r.lock_integrity).length, integrity_match: rows.filter((r) => r.integrity_match).length,
  missing_in_registry: rows.filter((r) => !r.exists_in_registry).map((r) => r.key), deprecated: rows.filter((r) => r.deprecated).map((r) => r.key),
  lt72: rows.filter((r) => !r.eligible_by_age).map((r) => r.key), is_latest_eligible: rows.filter((r) => r.is_latest_eligible).length,
  osv_locked_hits: rows.filter((r) => r.osv_locked.length).map((r) => r.key + ' ' + r.osv_locked.join(',')), control: control.map((c) => (c.vulns || []).length), vuln_ids: vulnIds.size };
console.log(JSON.stringify(stats, null, 1));
