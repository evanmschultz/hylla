// Overrides re-derivation, ai-sdk provider-utils pinning across candidates, dist-tag anomalies, 72h boundary.
import fs from 'node:fs';
import { createRequire } from 'node:module';
const APP = '/Users/evanschultz/Developer/hylla/hylla/main/app';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe';
const req = createRequire(APP + '/package.json');
const semver = req(APP + '/node_modules/.pnpm/semver@7.8.5/node_modules/semver');
const NOW = Date.parse('2026-09-14T21:00:00Z');
const rows = JSON.parse(fs.readFileSync(OUT + '/rows.json', 'utf8'));
const P = (n) => { const f = OUT + '/npm/' + encodeURIComponent(n) + '.json'; return fs.existsSync(f) ? JSON.parse(fs.readFileSync(f, 'utf8')) : null; };
const out = {};
for (const n of ['react-grab', 'react-doctor', 'deslop-js', 'bippy', 'oxc-parser', 'react-scan']) {
  const p = P(n); if (!p) { out[n] = 'NOT CACHED'; continue; }
  const vs = Object.keys(p.versions).filter((v) => semver.valid(v));
  out[n] = { fetched: p.fetched_utc, dist_tags: p['dist-tags'], max_version: semver.maxSatisfying(vs, '*', { includePrerelease: true }), max_stable: semver.maxSatisfying(vs, '*'), latest_time: p.time[p['dist-tags'].latest] };
}
const rg = P('react-grab'); out.react_grab_latest_deps = rg.versions[rg['dist-tags'].latest]?.dependencies; out.react_grab_0_2_0 = rg.versions['0.2.0']?.dependencies;
const rd = P('react-doctor'); out.react_doctor_latest_deps = rd.versions[rd['dist-tags'].latest]?.dependencies; out.react_doctor_0_9_12 = rd.versions['0.9.12']?.dependencies;
const dj = P('deslop-js'); out.deslop_latest_deps = dj.versions[dj['dist-tags'].latest]?.dependencies;
const rs = P('react-scan'); out.react_scan_0_5_7_deps = rs.versions['0.5.7']?.dependencies;
out.bippy_satisfies_0_6_1 = semver.maxSatisfying(Object.keys(P('bippy').versions), '^0.6.1');
out.oxc_satisfies_0_143 = semver.maxSatisfying(Object.keys(P('oxc-parser').versions), '^0.143.0');
// ai-sdk: provider-utils range at each direct's latest eligible and max in-range
const pu = P('@ai-sdk/provider-utils');
const puFixed = (v) => { try { return semver.satisfies(semver.minVersion(v) || '0.0.0', '>=4.0.33 <5.0.0-0') || semver.gte(semver.minVersion(v), '5.0.1'); } catch { return 'unparseable'; } };
out.ai_sdk = rows.filter((r) => r.direct && (r.name.startsWith('@ai-sdk/') || r.name === 'ai')).map((r) => {
  const p = P(r.name);
  const cand = [r.version, r.max_eligible_within_declared_ranges[0], r.latest_eligible_stable];
  return { name: r.name, per: cand.map((v) => ({ v, provider_utils: p.versions[v]?.dependencies?.['@ai-sdk/provider-utils'], provider: p.versions[v]?.dependencies?.['@ai-sdk/provider'], gateway: p.versions[v]?.dependencies?.['@ai-sdk/gateway'], peer: p.versions[v]?.peerDependencies })) };
});
out.provider_utils_eligible_fixed_4x = semver.maxSatisfying(Object.keys(pu.versions).filter((v) => NOW - Date.parse(pu.time[v]) > 72 * 3600e3), '>=4.0.33 <5.0.0');
// first 4.x ai-sdk versions pinning provider-utils >=4.0.33
out.first_fixed_in_range = rows.filter((r) => r.direct && (r.name.startsWith('@ai-sdk/') || r.name === 'ai')).map((r) => {
  const p = P(r.name);
  const vs = Object.keys(p.versions).filter((v) => semver.satisfies(v, r.direct.specifier) && !semver.prerelease(v)).sort(semver.compare);
  const f = vs.find((v) => { const d = p.versions[v]?.dependencies?.['@ai-sdk/provider-utils']; return d && semver.valid(d) && semver.gte(d, '4.0.33'); });
  return r.name + ' first-in-' + r.direct.specifier + ' pinning provider-utils>=4.0.33: ' + f + ' (' + (f && p.time[f]) + ')';
});
out.dist_tag_anomalies = rows.filter((r) => r.latest_eligible_stable && r.latest_tag && semver.valid(r.latest_tag) && semver.gt(r.latest_eligible_stable, r.latest_tag)).map((r) => r.name + ' latestTag=' + r.latest_tag + ' maxEligible=' + r.latest_eligible_stable);
out.latest_tag_prerelease_or_young = rows.filter((r) => r.direct && r.latest_tag !== r.latest_eligible_stable).map((r) => r.name + ' latest=' + r.latest_tag);
out.boundary_12h = rows.filter((r) => r.latest_eligible_release_utc && Math.abs(NOW - Date.parse(r.latest_eligible_release_utc) - 72 * 3600e3) < 12 * 3600e3).map((r) => r.name + '@' + r.latest_eligible_stable + ' ' + r.latest_eligible_release_utc);
out.nonsha512 = rows.filter((r) => !String(r.lock_integrity).startsWith('sha512-')).map((r) => r.key + ' ' + r.lock_integrity);
out.signatures_present = rows.filter((r) => r.registry_signatures > 0).length;
out.attestations_present = rows.filter((r) => r.registry_attestations).length;
out.licenses = Object.entries(rows.reduce((a, r) => { const l = typeof r.license === 'string' ? r.license : JSON.stringify(r.license); a[l] = (a[l] || 0) + 1; return a; }, {})).sort((a, b) => b[1] - a[1]);
out.pw = rows.filter((r) => /playwright/.test(r.name)).map((r) => r.key + ' ' + r.release_utc + ' ' + r.lock_integrity);
console.log(JSON.stringify(out, null, 1));
